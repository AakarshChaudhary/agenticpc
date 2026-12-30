from __future__ import annotations

import math
import re
import unicodedata
from typing import Any, Optional

from .gemini_client import GeminiBrain
from .protocol import CaptureData, PlannerAction, UiElement
from .som import crop_around


def _norm_to_phys(norm_val: int, origin: int, size: int) -> int:
    clamped = max(0, min(1000, norm_val))
    return origin + round((clamped / 1000.0) * max(1, size - 1))


def _words(text: str) -> str:
    if not text:
        return ""
    norm = unicodedata.normalize("NFKC", text.lower())
    return re.sub(r"[^\w\u0900-\u097F]+", " ", norm, flags=re.UNICODE).strip()


def _name_score(name: str, target: str) -> int:
    a = _words(name)
    b = _words(target)
    if not a or not b:
        return 0
    if a == b:
        return 3
    if len(b) >= 2 and f" {b} " in f" {a} ":
        return 2
    if len(a) >= 2 and f" {a} " in f" {b} ":
        return 2
    return 0


def _gap_px(el: UiElement, px: int, py: int) -> float:
    dx = max(el.rect.left - px, 0, px - el.rect.right)
    dy = max(el.rect.top - py, 0, py - el.rect.bottom)
    return math.hypot(dx, dy)


def _area_px(el: UiElement) -> int:
    return max(1, el.rect.right - el.rect.left) * max(1, el.rect.bottom - el.rect.top)


def aim_snap(
    elements: list[UiElement],
    px: int,
    py: int,
    target_desc: str,
    screen_w: int,
    screen_h: int,
) -> tuple[Optional[UiElement], int, int]:
    """Jiwa-style aim snapping: snap a vision click (px, py) + optional target label
    onto the exact matching UIA control center (or inside a text field).
    """
    if not elements:
        return None, px, py

    enabled = [el for el in elements if el.is_enabled]
    reach = 0.1 * max(screen_w, screen_h)

    def _pick_point(el: UiElement) -> tuple[int, int]:
        if el.control_type in ("Edit", "ComboBox"):
            if (
                _gap_px(el, px, py) == 0
                and px > el.rect.left + 2
                and px < el.rect.right - 2
            ):
                return px, el.center[1]
        return el.center

    if target_desc:
        best_score = 0
        found: list[UiElement] = []
        for el in enabled:
            score = _name_score(el.name, target_desc)
            if not score or _gap_px(el, px, py) > reach:
                continue
            if score > best_score:
                best_score = score
                found = []
            if score == best_score:
                found.append(el)

        found.sort(key=lambda e: (_gap_px(e, px, py), _area_px(e)))
        if found:
            first = found[0]
            second = found[1] if len(found) > 1 else None
            if not (
                second
                and (_gap_px(second, px, py) - _gap_px(first, px, py)) < 4
                and _gap_px(first, px, py) > 0
            ):
                sx, sy = _pick_point(first)
                return first, sx, sy
        else:
            far = [
                el
                for el in enabled
                if _name_score(el.name, target_desc) == 3
                and _gap_px(el, px, py) <= 2 * reach
            ]
            far.sort(key=lambda e: (_gap_px(e, px, py), _area_px(e)))
            if far:
                near = far[0]
                other = far[1] if len(far) > 1 else None
                if not (other and _gap_px(other, px, py) < 2 * _gap_px(near, px, py)):
                    sx, sy = _pick_point(near)
                    return near, sx, sy

    under = [el for el in enabled if _gap_px(el, px, py) == 0]
    if under:
        under.sort(key=_area_px)
        best = under[0]
        sx, sy = _pick_point(best)
        return best, sx, sy

    return None, px, py


def resolve_action_payload(
    action: PlannerAction,
    capture: CaptureData,
    elements: list[UiElement],
    brain: GeminiBrain,
    crop_verify: bool = False,
    background_mode: bool = False,
) -> tuple[dict[str, Any], str]:
    """Resolve a PlannerAction into a concrete native-win ExecuteAction payload."""
    el_map = {el.id: el for el in elements}
    matched_el: Optional[UiElement] = (
        el_map.get(action.element_id) if action.element_id is not None else None
    )

    if action.action_type == "launch_app":
        app_name = (action.text or action.target_description or "").strip()
        if not app_name:
            raise ValueError("launch_app action missing app name in text")
        return {"action": "launch_app", "name": app_name}, f"LaunchApp({app_name})"

    if action.action_type == "window_control":
        op = (action.operation or "").strip()
        if not op:
            raise ValueError("window_control action missing operation")
        target = (action.text or "active").strip()
        return (
            {
                "action": "window_control",
                "operation": op,
                "target": target,
                "target2": action.target2,
            },
            f"WindowControl({op}, {target}"
            + (f", {action.target2})" if action.target2 else ")"),
        )

    if action.action_type in ("click", "double_click", "right_click"):
        if matched_el is not None:
            cx, cy = matched_el.center
            method = f"UIA[{matched_el.id}] '{matched_el.name}' @({cx},{cy})"
            rid = matched_el.runtime_id
        elif action.x_norm is not None and action.y_norm is not None:
            px = _norm_to_phys(action.x_norm, capture.virtual_x, capture.width)
            py = _norm_to_phys(action.y_norm, capture.virtual_y, capture.height)
            snapped, cx, cy = aim_snap(
                elements,
                px,
                py,
                action.target_description,
                capture.width,
                capture.height,
            )
            if snapped is not None:
                matched_el = snapped
                rid = snapped.runtime_id
                method = f"AimSnap[{snapped.id}] '{snapped.name}' @({cx},{cy})"
            else:
                rid = None
                method = f"Vision[{action.x_norm},{action.y_norm}]->({cx},{cy})"
                if crop_verify and action.target_description:
                    crop_bytes, cx1, cy1, cw, ch = crop_around(capture, cx, cy, box_size=320)
                    refined = brain.refine_coordinates(action.target_description, crop_bytes)
                    if refined.confidence in ("high", "medium"):
                        cx = _norm_to_phys(refined.x_norm, cx1, cw)
                        cy = _norm_to_phys(refined.y_norm, cy1, ch)
                        method += f" -> CropVerify({refined.confidence})@({cx},{cy})"
        else:
            if action.element_id is not None:
                raise ValueError(
                    f"Invalid element_id={action.element_id}: not found in current UIA element list."
                )
            raise ValueError("Click action missing both element_id and x_norm/y_norm")

        button = "right" if action.action_type == "right_click" else "left"
        return (
            {
                "action": "click",
                "x": cx,
                "y": cy,
                "button": button,
                "double_click": action.action_type == "double_click",
                "runtime_id": rid,
                "target_rect": matched_el.rect.model_dump() if matched_el is not None else None,
                "background_mode": background_mode,
            },
            method,
        )

    if action.action_type == "type_text":
        if not action.text:
            raise ValueError("type_text action missing text")
        rid = matched_el.runtime_id if matched_el is not None else None
        method = f"TypeText({len(action.text)} chars)"
        if matched_el is not None:
            method += f" into UIA[{matched_el.id}]"
        return (
            {
                "action": "type_text",
                "text": action.text,
                "runtime_id": rid,
                "background_mode": background_mode,
            },
            method,
        )

    if action.action_type == "hotkey":
        if not action.keys:
            raise ValueError("hotkey action missing keys")
        return (
            {"action": "hotkey", "keys": action.keys},
            f"Hotkey({'+'.join(action.keys)})",
        )

    if action.action_type == "scroll":
        if matched_el is not None:
            cx, cy = matched_el.center
        elif action.x_norm is not None and action.y_norm is not None:
            cx = _norm_to_phys(action.x_norm, capture.virtual_x, capture.width)
            cy = _norm_to_phys(action.y_norm, capture.virtual_y, capture.height)
        else:
            cx = capture.virtual_x + capture.width // 2
            cy = capture.virtual_y + capture.height // 2
        return (
            {
                "action": "scroll",
                "x": cx,
                "y": cy,
                "delta_x": action.delta_x,
                "delta_y": action.delta_y,
            },
            f"Scroll({action.delta_x},{action.delta_y}) @({cx},{cy})",
        )

    if action.action_type == "drag":
        if None in (action.x_norm, action.y_norm, action.x2_norm, action.y2_norm):
            raise ValueError("drag action requires x_norm, y_norm, x2_norm, y2_norm")
        x1 = _norm_to_phys(action.x_norm or 0, capture.virtual_x, capture.width)
        y1 = _norm_to_phys(action.y_norm or 0, capture.virtual_y, capture.height)
        x2 = _norm_to_phys(action.x2_norm or 0, capture.virtual_x, capture.width)
        y2 = _norm_to_phys(action.y2_norm or 0, capture.virtual_y, capture.height)
        return (
            {"action": "drag", "x1": x1, "y1": y1, "x2": x2, "y2": y2},
            f"Drag({x1},{y1})->({x2},{y2})",
        )

    raise ValueError(f"Unsupported action_type for payload resolution: {action.action_type}")
