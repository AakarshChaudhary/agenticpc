from __future__ import annotations

from rich.console import Console
from rich.prompt import Confirm

from .config import SafetyConfig
from .protocol import PlannerAction

console = Console()


def check_safety(
    action: PlannerAction,
    safety_cfg: SafetyConfig,
    dry_run: bool,
) -> tuple[bool, str]:
    """Unified safety gate mirroring Freefall's local guardrails.

    Returns (allowed_to_execute_live, reason).
    """
    if dry_run:
        return False, "dry-run mode active"

    combined = f"{action.target_description} {action.text or ''} {action.thought}".lower()
    matched_kw = next((kw for kw in safety_cfg.risky_keywords if kw in combined), None)

    if action.is_risky or matched_kw:
        reason = action.risk_reason or (
            f"Matched sensitive keyword '{matched_kw}'" if matched_kw else "Flagged as risky by planner"
        )
        if not safety_cfg.confirm_risky_actions:
            return True, f"auto-allowed ({reason})"

        console.print(f"[bold yellow]SAFETY GATE:[/bold yellow] {reason}")
        console.print(f"  Action: [cyan]{action.action_type}[/cyan] -> {action.target_description}")
        if action.text:
            console.print(f"  Text: {action.text!r}")
        approved = Confirm.ask("Allow this action?", default=False)
        if not approved:
            return False, f"Blocked by user at safety gate ({reason})"

    return True, "approved"
