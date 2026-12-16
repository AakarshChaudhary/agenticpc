from __future__ import annotations

import os
import tomllib
from pathlib import Path
from dotenv import load_dotenv
from pydantic import BaseModel, Field


class ServerConfig(BaseModel):
    host: str = "127.0.0.1"
    port: int = 8765


class GeminiConfig(BaseModel):
    planner_model: str = "gemini-3.5-flash-lite"
    grounding_model: str = "gemini-3.5-flash-lite"
    fallback_models: list[str] = Field(
        default_factory=lambda: ["gemini-2.5-flash-lite", "gemini-2.5-flash"]
    )
    live_model: str = "gemini-4-live"
    live_thinking_level: str = "MINIMAL"
    live_fps: float = 1.0
    crop_verify: bool = True
    max_image_width: int = 1280
    thinking_budget: int | None = 0
    temperature: float = 0.1


class AgentConfig(BaseModel):
    dry_run_default: bool = True
    max_steps: int = 30
    step_delay_ms: int = 250
    background_mode: bool = False
    max_ui_elements: int = 120


class SafetyConfig(BaseModel):
    confirm_risky_actions: bool = True
    risky_keywords: list[str] = Field(
        default_factory=lambda: [
            "send",
            "submit",
            "pay",
            "purchase",
            "buy",
            "checkout",
            "order",
            "delete",
            "remove",
            "uninstall",
            "format",
            "shutdown",
            "restart",
            "password",
            "credit card",
            "transfer",
            "confirm",
        ]
    )


class AppConfig(BaseModel):
    server: ServerConfig = Field(default_factory=ServerConfig)
    gemini: GeminiConfig = Field(default_factory=GeminiConfig)
    agent: AgentConfig = Field(default_factory=AgentConfig)
    safety: SafetyConfig = Field(default_factory=SafetyConfig)
    gemini_api_key: str = ""


def find_project_root() -> Path:
    cwd = Path.cwd()
    for candidate in [cwd, *cwd.parents]:
        if (candidate / "pilot.toml").exists():
            return candidate
    return cwd


def load_config() -> AppConfig:
    root = find_project_root()
    env_path = root / ".env"
    if env_path.exists():
        load_dotenv(env_path)
    else:
        load_dotenv()

    toml_path = root / "pilot.toml"
    raw: dict = {}
    if toml_path.exists():
        with toml_path.open("rb") as f:
            raw = tomllib.load(f)

    cfg = AppConfig.model_validate(raw)
    cfg.gemini_api_key = os.environ.get("GEMINI_API_KEY", "").strip()
    return cfg
