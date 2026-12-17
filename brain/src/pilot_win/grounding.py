from __future__ import annotations

from typing import Any, Optional

from .gemini_client import GeminiBrain
from .loop_guard import match_uia_target
from .protocol import CaptureData, PlannerAction, UiElement
from .som import crop_around


def _norm_to_phys(norm_val: int, origin: int, size: int) -> int:
    clamped = max(0, min(1000, norm_val))
    return origin + round((clamped / 1000.0) * max(1, size - 1))


def resolve_action_payload(
    action: PlannerAction,
    capture: CaptureData,
    elements: list[UiElement],
    brain: GeminiBrain,
    crop_verify: bool = True,
    background_mode: bool = False,
) -> tuple[dict[str, Any], str]:
    """Resolve a PlannerAction into a concrete native-win ExecuteAction payload.

    Returns (payload_dict, resolution_method_description).
    """
    el_map = {el.id: el for el in elements}
    matched_el: Optional[UiElement] = (
        el_map.get(action.element_id) if action.element_id is not None else None
    )

    if action.action_type in ("click", "double_click", "right_click"):
        if matched_el is not None:
            cx, cy = matched_el.center
            method = f"UIA[{matched_el.id}] '{matched_el.name}' @({cx},{cy})"
            rid = matched_el.runtime_id
        elif action.x_norm is not None and action.y_norm is not None:
            cx = _norm_to_phys(action.x_norm, capture.virtual_x, capture.width)
            cy = _norm_to_phys(action.y_norm, capture.virtual_y, capture.height)
            rid = None
            method = f"Vision[{action.x_norm},{action.y_norm}]->({cx},{cy})"

            snapped = (
                match_uia_target(action.target_description, elements, near_xy=(cx, cy))
                if action.target_description
                else None
            )
            if snapped is not None:
                matched_el = snapped
                cx, cy = snapped.center
                rid = snapped.runtime_id
                method += f" -> UIASnap[{snapped.id}] '{snapped.name}' @({cx},{cy})"
            elif crop_verify and action.target_description:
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
