from __future__ import annotations

import time
from google import genai
from google.genai import errors, types

from .config import GeminiConfig
from .protocol import CropRefineResult, PlannerAction

SYSTEM_PROMPT = """You are Pilot, a precise Windows desktop automation agent.
You receive:
1. A user goal.
2. A Set-of-Mark (SoM) annotated screenshot where interactive UI elements are outlined and labeled with [ID] numbers.
3. A compact list of UI elements from Windows UI Automation (UIA).
4. History of previous actions taken.

ACCURACY RULES:
- ALWAYS prefer selecting `element_id` from the numbered SoM list when your target has a box around it.
- Only use `x_norm` / `y_norm` (0..1000 normalized across the screenshot) if the target is NOT in the UIA element list (e.g., canvas, custom icon, web video player).
- NEVER type `pilot` commands or interact with the terminal running Pilot itself. Accomplish the user's goal directly using Windows GUI or shortcuts (e.g., press `["win", "r"]` to open the Run dialog, type `notepad\n`).
- For typing into a field: first click/focus the input field (or if it is already focused, use `type_text`). When typing into a Run dialog or search/address bar that needs to be submitted, end `text` with `\n` (newline) to submit in a single step instead of wasting a separate step on Enter/OK.
- To copy text from a webpage: do NOT click on a static text paragraph repeatedly. Either `drag` across the text to highlight it and then press `["ctrl", "c"]`, or read the visible text from the screenshot and `type_text` it directly into the destination app.
- Use `hotkey` for fast, reliable Windows navigation (e.g., `["win", "r"]`, `["ctrl", "l"]`, `["alt", "tab"]`).
- Mark `is_risky = true` for any action that sends messages/emails, submits payments, deletes files, or changes security/system settings.
- When the goal is visibly complete on screen, return `action_type = "done"` with a clear `final_message`.
"""


class GeminiBrain:
    def __init__(self, api_key: str, cfg: GeminiConfig) -> None:
        if not api_key:
            raise ValueError(
                "GEMINI_API_KEY is not set. Add it to .env or your environment variables."
            )
        self.client = genai.Client(api_key=api_key)
        self.cfg = cfg

    def _generate_with_retry(
        self,
        primary_model: str,
        contents: list,
        config: types.GenerateContentConfig,
    ):
        models_to_try = [primary_model] + [
            m for m in self.cfg.fallback_models if m != primary_model
        ]
        last_err: Exception | None = None
        for model in models_to_try:
            active_config = config
            for attempt in range(3):
                try:
                    return self.client.models.generate_content(
                        model=model,
                        contents=contents,
                        config=active_config,
                    )
                except (errors.ServerError, errors.APIError) as e:
                    last_err = e
                    status = getattr(e, "code", None)
                    if status == 400 and getattr(active_config, "thinking_config", None) is not None:
                        # Some models reject thinking_budget=0; retry without thinking_config
                        active_config = active_config.model_copy(update={"thinking_config": None})
                        continue
                    if status in (429, 500, 503, 504):
                        time.sleep(1.0 * (2**attempt))
                        continue
                    # Model not found (404) or unsupported -> try next fallback model
                    if status == 404:
                        break
                    raise
        assert last_err is not None
        raise last_err

    def plan_next_step(
        self,
        goal: str,
        window_title: str,
        element_table: str,
        som_jpeg: bytes,
        history: list[str],
    ) -> PlannerAction:
        history_str = "\n".join(history[-8:]) if history else "(none yet)"
        prompt = (
            f"GOAL: {goal}\n"
            f"ACTIVE WINDOW: {window_title or '(unknown)'}\n\n"
            f"RECENT HISTORY:\n{history_str}\n\n"
            f"UI ELEMENTS (Set-of-Mark):\n{element_table or '(no UIA elements found; use x_norm/y_norm)'}\n\n"
            "Decide the single best next action."
        )

        thinking_cfg = (
            types.ThinkingConfig(thinking_budget=self.cfg.thinking_budget)
            if self.cfg.thinking_budget is not None
            else None
        )
        response = self._generate_with_retry(
            self.cfg.planner_model,
            contents=[
                types.Part.from_bytes(data=som_jpeg, mime_type="image/jpeg"),
                prompt,
            ],
            config=types.GenerateContentConfig(
                system_instruction=SYSTEM_PROMPT,
                temperature=self.cfg.temperature,
                thinking_config=thinking_cfg,
                response_mime_type="application/json",
                response_schema=PlannerAction,
            ),
        )
        if response.parsed is not None:
            return response.parsed  # type: ignore[return-value]
        return PlannerAction.model_validate_json(response.text)

    def refine_coordinates(
        self,
        target_description: str,
        crop_jpeg: bytes,
    ) -> CropRefineResult:
        prompt = (
            f"Locate the exact clickable center of: '{target_description}'.\n"
            "Return normalized coordinates [0..1000] within THIS cropped image."
        )
        response = self._generate_with_retry(
            self.cfg.grounding_model,
            contents=[
                types.Part.from_bytes(data=crop_jpeg, mime_type="image/jpeg"),
                prompt,
            ],
            config=types.GenerateContentConfig(
                temperature=0.0,
                response_mime_type="application/json",
                response_schema=CropRefineResult,
            ),
        )
        if response.parsed is not None:
            return response.parsed  # type: ignore[return-value]
        return CropRefineResult.model_validate_json(response.text)
