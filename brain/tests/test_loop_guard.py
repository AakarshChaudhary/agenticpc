import base64
from io import BytesIO
from PIL import Image, ImageDraw
import pytest

from pilot_win.grounding import resolve_action_payload
from pilot_win.loop_guard import (
    LoopGuard,
    action_fingerprint,
    compute_frame_diff,
    crop_diff_region,
    meaningful_frame_diff,
)
from pilot_win.protocol import CaptureData, PlannerAction, PlannerBatch, Rect, UiElement


def test_loop_guard_blocks_repeated_noop_but_allows_screen_changes() -> None:
    guard = LoopGuard(max_same_state_repeats=2, max_consecutive_no_change=5)
    act = PlannerAction(thought="click btn", action_type="click", element_id=3)

    ok, _ = guard.check_before_action(act, "hash_a")
    assert ok
    changed, note = guard.record_after_action(act, "hash_a", "hash_a")
    assert not changed
    assert "NO_SCREEN_CHANGE" in note

    ok, warn = guard.check_before_action(act, "hash_a")
    assert ok
    assert warn is not None
    guard.record_after_action(act, "hash_a", "hash_a")

    ok, block_msg = guard.check_before_action(act, "hash_a")
    assert not ok
    assert block_msg is not None and "LOOP_BLOCKED" in block_msg

    ok, _ = guard.check_before_action(act, "hash_b")
    assert ok
    changed, note = guard.record_after_action(act, "hash_b", "hash_c")
    assert changed
    assert note == ""
    assert guard.consecutive_no_change == 0


def test_action_fingerprint_buckets_jittery_coords() -> None:
    a1 = PlannerAction(thought="t", action_type="click", x_norm=501, y_norm=250)
    a2 = PlannerAction(thought="t", action_type="click", x_norm=503, y_norm=251)
    assert action_fingerprint(a1) == action_fingerprint(a2)


def test_hallucinated_element_id_raises_clear_error() -> None:
    cap = CaptureData(
        width=100,
        height=100,
        virtual_x=0,
        virtual_y=0,
        format="jpeg",
        frame_hash="h1",
        image_base64="",
    )
    el = UiElement(
        id=1,
        name="OK",
        rect=Rect(left=0, top=0, right=20, bottom=20),
        center=(10, 10),
    )
    act = PlannerAction(thought="bad id", action_type="click", element_id=999)
    with pytest.raises(ValueError, match="Invalid element_id=999"):
        resolve_action_payload(act, cap, [el], brain=None, crop_verify=False)  # type: ignore[arg-type]


def test_uia_snap_skips_crop_verify_when_element_is_nearby() -> None:
    cap = CaptureData(
        width=1000,
        height=1000,
        virtual_x=0,
        virtual_y=0,
        format="jpeg",
        frame_hash="h1",
        image_base64="",
    )
    el = UiElement(
        id=7,
        name="Save",
        control_type="Button",
        rect=Rect(left=480, top=480, right=540, bottom=520),
        center=(510, 500),
        runtime_id=[1, 2, 3],
    )
    act = PlannerAction(
        thought="click save",
        action_type="click",
        x_norm=500,
        y_norm=495,
        target_description="Save button",
    )
    payload, method = resolve_action_payload(act, cap, [el], brain=None, crop_verify=True)  # type: ignore[arg-type]
    assert payload["x"] == 510
    assert payload["y"] == 500
    assert payload["runtime_id"] == [1, 2, 3]
    assert "AimSnap[7]" in method


def test_meaningful_frame_diff_ignores_tiny_caret_blink() -> None:
    def _b64(draw_rect: tuple[int, int, int, int] | None = None) -> str:
        im = Image.new("RGB", (320, 200), (255, 255, 255))
        if draw_rect is not None:
            ImageDraw.Draw(im).rectangle(draw_rect, fill=(0, 0, 0))
        buf = BytesIO()
        im.save(buf, format="JPEG")
        return base64.b64encode(buf.getvalue()).decode("ascii")

    base = _b64()
    tiny_blink = _b64((10, 10, 11, 14))
    big_dialog = _b64((40, 40, 220, 160))

    assert not meaningful_frame_diff(base, tiny_blink, min_area_frac=0.005)
    assert meaningful_frame_diff(base, big_dialog, min_area_frac=0.005)

    frac, box = compute_frame_diff(base, big_dialog)
    assert 0.30 < frac < 0.70
    assert box is not None
    crop_bytes, note = crop_diff_region(big_dialog, box)
    assert len(crop_bytes) > 0
    assert "Screen update: only the region" in note


def test_planner_batch_validates_1_to_6_actions() -> None:
    batch = PlannerBatch(
        thought="click and type",
        actions=[
            PlannerAction(thought="click", action_type="click", element_id=1),
            PlannerAction(thought="type", action_type="type_text", text="hello"),
            PlannerAction(thought="submit", action_type="hotkey", keys=["enter"]),
        ],
    )
    assert len(batch.actions) == 3


def test_loop_guard_blocks_repeating_cycle_even_when_screen_changes() -> None:
    guard = LoopGuard()
    cycle = [
        PlannerAction(thought="four", action_type="click", element_id=25),
        PlannerAction(thought="mul", action_type="click", element_id=17),
        PlannerAction(thought="seven", action_type="click", element_id=28),
        PlannerAction(thought="eq", action_type="click", element_id=20),
    ]
    for i, act in enumerate(cycle):
        ok, _ = guard.check_before_action(act, f"h{i}")
        assert ok
        guard.record_after_action(act, f"h{i}", f"h{i + 1}")

    for i, act in enumerate(cycle[:-1]):
        ok, _ = guard.check_before_action(act, f"h{i + 10}")
        assert ok
        guard.record_after_action(act, f"h{i + 10}", f"h{i + 11}")

    ok, msg = guard.check_before_action(cycle[-1], "h20")
    assert not ok
    assert msg is not None and "cycle" in msg
