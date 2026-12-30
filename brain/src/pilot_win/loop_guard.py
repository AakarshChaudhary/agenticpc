from __future__ import annotations

import asyncio
import base64
import math
import re
from io import BytesIO
from typing import TYPE_CHECKING, Optional

from PIL import Image, ImageChops

from .protocol import CaptureData, PlannerAction, UiElement

if TYPE_CHECKING:
    from .ws_client import NativeWinClient


def action_fingerprint(action: PlannerAction) -> str:
    """Return a canonical fingerprint for loop detection.

    Coordinates are bucketed to a coarse grid so minor +-3px jitter on
    repeated failed clicks is still recognized as the same stuck action.
    """
    atype = action.action_type
    if atype in ("click", "double_click", "right_click"):
        if action.element_id is not None:
            return f"{atype}:el={action.element_id}"
        bx = (action.x_norm or 0) // 12
        by = (action.y_norm or 0) // 12
        return f"{atype}:xy={bx},{by}"
    if atype == "type_text":
        return f"type:el={action.element_id}:{(action.text or '').strip()}"
    if atype == "hotkey":
        keys = "+".join(k.strip().lower() for k in (action.keys or []))
        return f"hotkey:{keys}"
    if atype == "scroll":
        direction = "down" if action.delta_y < 0 else ("up" if action.delta_y > 0 else "h")
        bx = (action.x_norm // 50) if action.x_norm is not None else "c"
        by = (action.y_norm // 50) if action.y_norm is not None else "c"
        return f"scroll:{direction}:{bx},{by}"
    if atype == "drag":
        x1 = (action.x_norm or 0) // 20
        y1 = (action.y_norm or 0) // 20
        x2 = (action.x2_norm or 0) // 20
        y2 = (action.y2_norm or 0) // 20
        return f"drag:{x1},{y1}->{x2},{y2}"
    return atype


class LoopGuard:
    """Detects identical no-op action loops and consecutive stale-screen steps
    (ported from Freefall's `_repeats` / `_after_repeat` in `brain/loop.py`).
    """

    def __init__(self, max_same_state_repeats: int = 2, max_consecutive_no_change: int = 5) -> None:
        self.max_same_state_repeats = max_same_state_repeats
        self.max_consecutive_no_change = max_consecutive_no_change
        self._state_action_counts: dict[tuple[str, str], int] = {}
        self.consecutive_no_change: int = 0
        self._last_fp: str = ""
        self._consecutive_same_fp: int = 0
        self._recent_fps: list[str] = []

    def check_before_action(
        self, action: PlannerAction, current_frame_hash: str
    ) -> tuple[bool, Optional[str]]:
        fp = action_fingerprint(action)
        if (
            self._consecutive_same_fp >= 3
            and fp == self._last_fp
            and action.action_type not in ("scroll", "wait")
        ):
            return (
                False,
                f"LOOP_BLOCKED: Action '{fp}' already ran {self._consecutive_same_fp} times in a row. "
                "Do NOT repeat it; choose a different target or strategy.",
            )
        if action.action_type not in ("scroll", "wait") and len(self._recent_fps) >= 5:
            candidate = self._recent_fps + [fp]
            for cycle_len in range(3, 7):
                if len(candidate) >= 2 * cycle_len and (
                    candidate[-cycle_len:] == candidate[-2 * cycle_len : -cycle_len]
                ):
                    return (
                        False,
                        f"LOOP_BLOCKED: Repeating {cycle_len}-step action cycle ending in '{fp}'. "
                        "Check the current screenshot — if the goal is already complete, call task_done(summary=...) immediately.",
                    )
        count = self._state_action_counts.get((fp, current_frame_hash), 0)
        if count >= self.max_same_state_repeats:
            return (
                False,
                f"LOOP_BLOCKED: Action '{fp}' already ran {count} times on this exact screen "
                "without changing anything. Choose a different element, raw coordinates, "
                "hotkey, or scroll instead.",
            )
        if count == 1:
            return (
                True,
                f"Action '{fp}' previously produced no screen change; retrying once.",
            )
        return True, None

    def record_after_action(
        self,
        action: PlannerAction,
        hash_before: str,
        hash_after: str,
    ) -> tuple[bool, str]:
        fp = action_fingerprint(action)
        if fp == self._last_fp:
            self._consecutive_same_fp += 1
        else:
            self._last_fp = fp
            self._consecutive_same_fp = 1
        self._recent_fps.append(fp)
        if len(self._recent_fps) > 16:
            self._recent_fps = self._recent_fps[-16:]
        key = (fp, hash_before)
        self._state_action_counts[key] = self._state_action_counts.get(key, 0) + 1

        changed = hash_after != hash_before
        if changed:
            self.consecutive_no_change = 0
            return True, ""

        self.consecutive_no_change += 1
        note = "NO_SCREEN_CHANGE (screen identical to before action)"
        if self.consecutive_no_change >= 3:
            note += (
                f" — {self.consecutive_no_change} consecutive actions had no visible effect; "
                "switch strategy (hotkey, scroll, or click_coords)"
            )
        return False, note

    def should_abort_stale(self) -> bool:
        return self.consecutive_no_change >= self.max_consecutive_no_change


async def wait_for_screen_settle(
    ws: "NativeWinClient",
    hash_before: str,
    min_wait_ms: int = 50,
    max_wait_ms: int = 200,
    poll_ms: int = 60,
) -> CaptureData:
    """Poll screen capture after an action so fast UI updates return immediately
    and slower transitions get up to `max_wait_ms` to appear.
    """
    await asyncio.sleep(min_wait_ms / 1000.0)
    elapsed = min_wait_ms
    latest = await ws.capture_screen(fmt="jpeg")
    if latest.frame_hash != hash_before:
        await asyncio.sleep(0.06)
        return await ws.capture_screen(fmt="jpeg")

    while elapsed < max_wait_ms:
        step = min(poll_ms, max_wait_ms - elapsed)
        await asyncio.sleep(step / 1000.0)
        elapsed += step
        latest = await ws.capture_screen(fmt="jpeg")
        if latest.frame_hash != hash_before:
            await asyncio.sleep(0.06)
            return await ws.capture_screen(fmt="jpeg")

    return latest


# --- Freefall-ported frame diffing & fuzzy UIA target matching ---

_TEXT_CONTROL_TYPES = {"Edit", "Document", "ComboBox"}
_BUTTON_CONTROL_TYPES = {
    "Button", "SplitButton", "MenuItem", "TabItem", "Hyperlink",
    "CheckBox", "RadioButton", "ListItem", "TreeItem",
}
_ROLE_HINTS: dict[str, set[str]] = {
    "field": _TEXT_CONTROL_TYPES,
    "box": _TEXT_CONTROL_TYPES,
    "input": _TEXT_CONTROL_TYPES,
    "textbox": _TEXT_CONTROL_TYPES,
    "searchbox": _TEXT_CONTROL_TYPES,
    "bar": _TEXT_CONTROL_TYPES,
    "button": _BUTTON_CONTROL_TYPES,
    "link": {"Hyperlink"},
    "checkbox": {"CheckBox"},
    "tab": {"TabItem", "RadioButton"},
    "menu": {"MenuItem", "SplitButton"},
}
_STOP_WORDS = {
    "the", "a", "an", "on", "in", "of", "to", "at", "for", "please",
    "that", "this", "it", "one", "item", "element", "named", "called",
    "labeled", "with", "list", "page", "screen", "window", "click",
    "open", "press", "tap",
}


def _norm_words(text: str) -> list[str]:
    out: list[str] = []
    for w in re.findall(r"[a-z0-9]+", text.lower()):
        out.append(w[:-1] if len(w) > 3 and w.endswith("s") and not w.endswith("ss") else w)
    return out


def match_uia_target(
    target_desc: str,
    elements: list[UiElement],
    near_xy: tuple[int, int] | None = None,
    max_dist_px: int = 80,
    threshold: float = 0.75,
) -> Optional[UiElement]:
    """Fuzzy-match a textual target description against Windows UIA elements
    (ported from Freefall's `live/resolve.py`).
    """
    if not target_desc or not elements:
        return None
    toks = _norm_words(target_desc)
    roles: set[str] | None = None
    filtered: list[str] = []
    for t in toks:
        if t in _ROLE_HINTS and roles is None:
            roles = _ROLE_HINTS[t]
        elif t not in _STOP_WORDS:
            filtered.append(t)
    if not filtered and not roles:
        return None

    best_el: Optional[UiElement] = None
    best_score = 0.0
    for el in elements:
        if not el.is_enabled:
            continue
        if near_xy is not None:
            dist = math.hypot(el.center[0] - near_xy[0], el.center[1] - near_xy[1])
            if dist > max_dist_px:
                continue
        label_words = set(_norm_words(f"{el.name} {el.automation_id}"))
        if not filtered:
            score = 0.6 if roles else 0.0
        else:
            hits = sum(
                1
                for w in filtered
                if w in label_words
                or any(x.startswith(w) or w.startswith(x) for x in label_words if len(x) > 2)
            )
            score = hits / len(filtered)
            clean_query = " ".join(filtered)
            clean_name = " ".join(_norm_words(el.name))
            if clean_query and clean_name:
                if clean_name == clean_query:
                    score = max(score, 0.95)
                elif clean_query in clean_name or clean_name in clean_query:
                    score = max(score, 0.75)
        if roles:
            score = score + 0.3 if el.control_type in roles else score * 0.5
        score = min(score, 1.0)
        if score > best_score:
            best_score = score
            best_el = el

    return best_el if best_score >= threshold else None


def compute_frame_diff(
    prev_b64: str,
    cur_b64: str,
    threshold: int = 24,
) -> tuple[float, tuple[int, int, int, int] | None]:
    """Return (changed_area_fraction, bbox_in_cur_pixels) between two base64 JPEGs
    (ported from Freefall's `diff_box` in `live/agent.py`).
    """
    if not prev_b64:
        return 1.0, None
    try:
        with Image.open(BytesIO(base64.b64decode(prev_b64))) as im_a, Image.open(
            BytesIO(base64.b64decode(cur_b64))
        ) as im_b:
            if im_a.size != im_b.size:
                return 1.0, (0, 0, im_b.width, im_b.height)
            w = 160
            h = max(1, round(im_b.height * w / max(1, im_b.width)))
            a = im_a.convert("L").resize((w, h))
            b = im_b.convert("L").resize((w, h))
            d = ImageChops.difference(a, b).point(lambda v: 255 if v > threshold else 0)
            box = d.getbbox()
            if box is None:
                return 0.0, None
            sx, sy = im_b.width / w, im_b.height / h
            full = (
                int(box[0] * sx),
                int(box[1] * sy),
                min(im_b.width, int(box[2] * sx) + 1),
                min(im_b.height, int(box[3] * sy) + 1),
            )
            frac = (box[2] - box[0]) * (box[3] - box[1]) / (w * h)
            return frac, full
    except Exception:
        return 1.0, None


def crop_diff_region(
    cur_b64: str,
    box: tuple[int, int, int, int],
    pad: int = 24,
) -> tuple[bytes, str]:
    """Crop the changed region with padding (ported from Freefall's `_crop`)."""
    with Image.open(BytesIO(base64.b64decode(cur_b64))) as im:
        img = im.convert("RGB")
        x0 = max(0, box[0] - pad)
        y0 = max(0, box[1] - pad)
        x1 = min(img.width, box[2] + pad)
        y1 = min(img.height, box[3] + pad)
        buf = BytesIO()
        img.crop((x0, y0, x1, y1)).save(buf, "JPEG", quality=75)
        note = (
            f"Screen update: only the region x={x0} y={y0} w={x1 - x0} h={y1 - y0} "
            f"of the {img.width}x{img.height} screen changed; this image is that region."
        )
        return buf.getvalue(), note


def meaningful_frame_diff(
    prev_b64: str,
    cur_b64: str,
    threshold: int = 24,
    min_area_frac: float = 0.002,
) -> bool:
    """Return True only when the visual difference between two base64 JPEGs
    exceeds `min_area_frac`, ignoring blinking carets and taskbar clock ticks.
    """
    frac, _ = compute_frame_diff(prev_b64, cur_b64, threshold=threshold)
    return frac >= min_area_frac
