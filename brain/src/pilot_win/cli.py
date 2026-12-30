from __future__ import annotations

import argparse
import asyncio
import sys
from rich.console import Console

from .agent import run_task
from .config import load_config
from .live_agent import run_live_stream_task

console = Console()


def main() -> None:
    parser = argparse.ArgumentParser(
        prog="pilot",
        description="Pilot: Windows Desktop Control Agent (Google Gemini)",
    )
    parser.add_argument("goal", nargs="+", help="Natural language task to perform")
    parser.add_argument(
        "--background",
        action="store_true",
        help="Prefer Windows UIA Invoke/Value patterns without moving the physical cursor",
    )
    parser.add_argument(
        "--model",
        type=str,
        default=None,
        help="Override Gemini model (e.g. gemini-2.5-flash, gemini-2.5-pro)",
    )
    parser.add_argument(
        "-y",
        "--yes",
        action="store_true",
        help="Skip interactive safety confirmation prompts",
    )
    args = parser.parse_args()

    cfg = load_config()
    if args.model:
        cfg.gemini.planner_model = args.model
        cfg.gemini.grounding_model = args.model
        cfg.gemini.live_model = args.model
    if args.yes:
        cfg.safety.confirm_risky_actions = False

    if not cfg.gemini_api_key:
        console.print(
            "[bold red]Error:[/bold red] GEMINI_API_KEY is not set. "
            "Copy .env.example to .env and add your Google Gemini API key."
        )
        sys.exit(1)

    goal_text = " ".join(args.goal)
    bg_mode = args.background or cfg.agent.background_mode

    try:
        try:
            asyncio.run(run_live_stream_task(goal_text, cfg, background=bg_mode))
        except Exception as live_err:
            console.print(
                f"\n[yellow]Live stream unavailable ({live_err}); falling back to {cfg.gemini.planner_model}...[/yellow]"
            )
            asyncio.run(run_task(goal_text, cfg, background=bg_mode))
    except KeyboardInterrupt:
        console.print("\n[yellow]Interrupted by user.[/yellow]")


if __name__ == "__main__":
    main()
