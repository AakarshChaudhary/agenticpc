import base64
import io
from PIL import Image

from freefall_win.config import SafetyConfig
from freefall_win.gemini_client import GeminiBrain
from freefall_win.grounding import resolve_action_payload
from freefall_win.protocol import (
    CaptureData,
    CropRefineResult,
    PlannerAction,
    Rect,
    UiElement,
)
from freefall_win.safety import check_safety
from freefall_win.som import crop_around, render_som


class _DummyBrain(GeminiBrain):
    def __init__(self) -> None:
        pass

    def refine_coordinates(self, target_description: str, crop_jpeg: bytes) -> CropRefineResult:
        return CropRefineResult(x_norm=500, y_norm=500, confidence="high")


def _make_capture(w: int = 1920, h: int = 1080, vx: int = -1920, vy: int = 0) -> CaptureData:
    img = Image.new("RGB", (w, h), color=(30, 40, 50))
    buf = io.BytesIO()
    img.save(buf, format="JPEG")
    return CaptureData(
        width=w,
        height=h,
        virtual_x=vx,
        virtual_y=vy,
        format="jpeg",
        frame_hash="deadbeef",
        image_base64=base64.b64encode(buf.getvalue()).decode("ascii"),
    )


def test_som_and_uia_grounding_with_negative_virtual_origin() -> None:
    cap = _make_capture(w=1920, h=1080, vx=-1920, vy=0)
    el = UiElement(
        id=1,
        name="Save",
        control_type="Button",
        rect=Rect(left=-1820, top=100, right=-1720, bottom=140),
        center=(-1770, 120),
        supports_invoke=True,
        runtime_id=[42, 7],
    )
    som_bytes, table = render_som(cap, [el])
    assert len(som_bytes) > 0
    assert '[1] Button "Save" @(-1770,120) (invoke)' in table

    action = PlannerAction(
        thought="Click Save",
        action_type="click",
        element_id=1,
        target_description="Save button",
    )
    payload, method = resolve_action_payload(
        action, cap, [el], _DummyBrain(), crop_verify=True, background_mode=True
    )
    assert payload["x"] == -1770
    assert payload["y"] == 120
    assert payload["runtime_id"] == [42, 7]
    assert payload["background_mode"] is True
    assert "UIA[1]" in method


def test_vision_fallback_and_crop_verify() -> None:
    cap = _make_capture(w=1000, h=1000, vx=0, vy=0)
    action = PlannerAction(
        thought="Click custom icon",
        action_type="click",
        x_norm=500,
        y_norm=500,
        target_description="Custom icon",
    )
    payload, method = resolve_action_payload(
        action, cap, [], _DummyBrain(), crop_verify=True, background_mode=False
    )
    assert abs(payload["x"] - 500) <= 2
    assert abs(payload["y"] - 500) <= 2
    assert "CropVerify" in method

    crop_bytes, cx1, cy1, cw, ch = crop_around(cap, 500, 500, box_size=320)
    assert len(crop_bytes) > 0
    assert cw == 320 and ch == 320
    assert cx1 == 340 and cy1 == 340


def test_safety_gate_blocks_dry_run_and_flags_risky() -> None:
    cfg = SafetyConfig(confirm_risky_actions=True)
    action = PlannerAction(
        thought="Send email",
        action_type="click",
        element_id=2,
        target_description="Send button",
        is_risky=True,
        risk_reason="Sends an external email",
    )
    allowed, msg = check_safety(action, cfg, dry_run=True)
    assert not allowed
    assert "dry-run" in msg
