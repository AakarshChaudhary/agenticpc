from __future__ import annotations

from typing import Literal, Optional
from pydantic import BaseModel, Field


class Rect(BaseModel):
    left: int
    top: int
    right: int
    bottom: int


class UiElement(BaseModel):
    id: int
    name: str = ""
    control_type: str = "Control"
    automation_id: str = ""
    class_name: str = ""
    rect: Rect
    center: tuple[int, int]
    is_enabled: bool = True
    supports_invoke: bool = False
    supports_value: bool = False
    runtime_id: list[int] = Field(default_factory=list)


class CaptureData(BaseModel):
    width: int
    height: int
    virtual_x: int
    virtual_y: int
    format: str
    frame_hash: str
    image_base64: str


class UiTreeData(BaseModel):
    window_title: str
    elements: list[UiElement]


class PlannerAction(BaseModel):
    thought: str = Field(
        description="Brief observation of the current screen and why this next step is needed."
    )
    action_type: Literal[
        "click",
        "double_click",
        "right_click",
        "type_text",
        "hotkey",
        "scroll",
        "drag",
        "wait",
        "done",
        "fail",
    ]
    element_id: Optional[int] = Field(
        default=None,
        description="Set-of-Mark [ID] from the UI element list. Strongly preferred over raw coordinates whenever the target is numbered.",
    )
    x_norm: Optional[int] = Field(
        default=None,
        description="Normalized X coordinate [0..1000] across the screenshot width (only if element_id is not available).",
    )
    y_norm: Optional[int] = Field(
        default=None,
        description="Normalized Y coordinate [0..1000] across the screenshot height (only if element_id is not available).",
    )
    x2_norm: Optional[int] = Field(
        default=None,
        description="Normalized drag end X [0..1000] (for drag only).",
    )
    y2_norm: Optional[int] = Field(
        default=None,
        description="Normalized drag end Y [0..1000] (for drag only).",
    )
    target_description: str = Field(
        default="",
        description="Short human-readable label of what is being targeted (e.g. 'Chrome address bar', 'Send button').",
    )
    text: Optional[str] = Field(
        default=None,
        description="Text to type (for type_text only).",
    )
    keys: Optional[list[str]] = Field(
        default=None,
        description="Key names to press together, e.g. ['ctrl', 'l'] or ['enter'] (for hotkey only).",
    )
    delta_x: int = Field(default=0, description="Horizontal scroll notches.")
    delta_y: int = Field(default=0, description="Vertical scroll notches (negative=down, positive=up).")
    is_risky: bool = Field(
        default=False,
        description="True if this action sends messages/emails, makes a purchase, deletes data, or modifies critical settings.",
    )
    risk_reason: Optional[str] = Field(
        default=None,
        description="If is_risky is True, explain why.",
    )
    final_message: Optional[str] = Field(
        default=None,
        description="Summary for the user when action_type is 'done' or 'fail'.",
    )


class CropRefineResult(BaseModel):
    x_norm: int = Field(description="Refined X [0..1000] inside the cropped image.")
    y_norm: int = Field(description="Refined Y [0..1000] inside the cropped image.")
    confidence: str = Field(description="high, medium, or low")


class VerifyDoneResult(BaseModel):
    is_done: bool = Field(description="True only if the user's goal is visibly complete on screen.")
    reason: str = Field(description="Brief visual evidence supporting or refuting completion.")


class PlannerBatch(BaseModel):
    thought: str = Field(
        description="Brief observation of the current screen and plan for this turn."
    )
    actions: list[PlannerAction] = Field(
        description=(
            "1 to 6 confident sequential actions for this turn (e.g., click input, type_text, hotkey enter). "
            "Stop the list at any action that opens an app, loads a page, or changes the screen."
        ),
        min_length=1,
        max_length=6,
    )
