import base64
import io
from PIL import Image

from pilot_win.grounding import aim_snap
from pilot_win.local_commands import match_local_command
from pilot_win.protocol import CaptureData, Rect, UiElement
from pilot_win.som import render_som


def _make_el(
    eid: int,
    name: str,
    control_type: str = "Button",
    left: int = 100,
    top: int = 100,
    right: int = 200,
    bottom: int = 140,
) -> UiElement:
    return UiElement(
        id=eid,
        name=name,
        control_type=control_type,
        rect=Rect(left=left, top=top, right=right, bottom=bottom),
        center=((left + right) // 2, (top + bottom) // 2),
        is_enabled=True,
        runtime_id=[1, eid],
    )


def test_local_commands_en_hi_hinglish():
    assert match_local_command("open chrome") == (
        {"action": "launch_app", "name": "chrome"},
        "Local: launch chrome",
    )
    assert match_local_command("नोटपैड खोलो") == (
        {"action": "launch_app", "name": "notepad"},
        "Local: launch notepad",
    )
    assert match_local_command("chrome aur notepad side by side laga do") == (
        {
            "action": "window_control",
            "operation": "side_by_side",
            "target": "chrome",
            "target2": "notepad",
        },
        "Local: arrange chrome and notepad side by side",
    )
    assert match_local_command("notepad ko right side lagao") == (
        {"action": "window_control", "operation": "snap_right", "target": "notepad"},
        "Local: snap_right notepad",
    )
    assert match_local_command("close chrome") == (
        {"action": "window_control", "operation": "close", "target": "chrome"},
        "Local: close chrome",
    )
    # Multi-step commands must NOT be intercepted locally
    assert match_local_command("open chrome and search for weather") is None
    assert match_local_command("notepad kholo aur hello type karo") is None


def test_aim_snap_locks_to_matching_control_and_field_caret():
    elements = [
        _make_el(1, "Review", "Button", left=500, top=300, right=580, bottom=340),
        _make_el(2, "Cancel", "Button", left=600, top=300, right=680, bottom=340),
        _make_el(3, "Search", "Edit", left=200, top=50, right=500, bottom=90),
    ]
    # Slightly off click near "Review" snaps to exact center (540, 320)
    el, sx, sy = aim_snap(elements, 595, 345, "Review", 1920, 1080)
    assert el is not None and el.id == 1
    assert (sx, sy) == (540, 320)

    # Click inside Edit field keeps x so caret lands where aimed, centers y
    el_f, fx, fy = aim_snap(elements, 260, 72, "Search", 1920, 1080)
    assert el_f is not None and el_f.id == 3
    assert (fx, fy) == (260, 70)


def test_render_som_returns_clean_hints_without_reencoding():
    img = Image.new("RGB", (800, 600), color=(255, 255, 255))
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=80)
    raw_bytes = buf.getvalue()

    cap = CaptureData(
        width=800,
        height=600,
        virtual_x=0,
        virtual_y=0,
        format="jpeg",
        frame_hash="abc",
        image_base64=base64.b64encode(raw_bytes).decode("ascii"),
    )
    elements = [_make_el(1, "Submit", "Button", left=400, top=300, right=480, bottom=340)]
    out_bytes, hints = render_som(cap, elements, max_width=1024)
    assert out_bytes == raw_bytes
    assert '["button", "Submit", 550, 533]' in hints
