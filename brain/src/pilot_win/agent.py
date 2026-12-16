from __future__ import annotations

import asyncio
from rich.console import Console
from rich.panel import Panel

from .config import AppConfig
from .gemini_client import GeminiBrain
from .grounding import resolve_action_payload
from .safety import check_safety
from .som import render_som
from .ws_client import NativeWinClient

console = Console()


async def run_task(
    goal: str,
    cfg: AppConfig,
    live: bool = False,
    background: bool = False,
) -> None:
    dry_run = not live
    ws_url = f"ws://{cfg.server.host}:{cfg.server.port}"
    client = NativeWinClient(ws_url)
    brain = GeminiBrain(api_key=cfg.gemini_api_key, cfg=cfg.gemini)

    def _on_abort(reason: str) -> None:
        console.print(f"\n[bold red]KILL SWITCH:[/bold red] {reason}")

    client.on_abort = _on_abort

    await client.connect()
    await client.reset_abort()

    mode_label = "[bold red]LIVE[/bold red]" if live else "[bold green]DRY-RUN[/bold green]"
    console.print(
        Panel(
            f"Goal: [bold]{goal}[/bold]\n"
            f"Mode: {mode_label} | Model: [cyan]{cfg.gemini.planner_model}[/cyan] | "
            f"Background: {background}\n"
            f"Emergency Stop: Double-tap [bold]Esc[/bold] at any time.",
            title="Pilot (Gemini)",
        )
    )

    history: list[str] = []
    finished = False

    try:
        for step in range(1, cfg.agent.max_steps + 1):
            if client.aborted:
                console.print("[bold red]Stopping loop due to kill switch.[/bold red]")
                finished = True
                break

            capture, ui_tree = await asyncio.gather(
                client.capture_screen(fmt="jpeg"),
                client.get_ui_tree(max_elements=cfg.agent.max_ui_elements),
            )

            som_jpeg, element_table = render_som(
                capture, ui_tree.elements, max_width=cfg.gemini.max_image_width
            )

            action = await asyncio.to_thread(
                brain.plan_next_step,
                goal,
                ui_tree.window_title,
                element_table,
                som_jpeg,
                history,
            )

            console.print(f"\n[bold cyan]Step {step}/{cfg.agent.max_steps}[/bold cyan]")
            console.print(f"  Thought: {action.thought}")

            if action.action_type == "done":
                console.print(f"[bold green]DONE:[/bold green] {action.final_message or 'Goal completed.'}")
                finished = True
                break

            if action.action_type == "fail":
                console.print(f"[bold red]FAILED:[/bold red] {action.final_message or 'Cannot complete goal.'}")
                finished = True
                break

            if action.action_type == "wait":
                console.print("  Waiting 1.5s for UI to settle...")
                history.append(f"Step {step}: wait")
                await asyncio.sleep(1.5)
                continue

            payload, ground_method = await asyncio.to_thread(
                resolve_action_payload,
                action,
                capture,
                ui_tree.elements,
                brain,
                cfg.gemini.crop_verify,
                background,
            )
            console.print(f"  Grounding: [magenta]{ground_method}[/magenta]")

            allowed, safety_msg = check_safety(action, cfg.safety, dry_run=dry_run)
            if not allowed and not dry_run:
                console.print(f"  [yellow]Skipped:[/yellow] {safety_msg}")
                history.append(f"Step {step}: BLOCKED ({safety_msg})")
                break

            res = await client.execute_action(payload, dry_run=dry_run)
            if dry_run:
                console.print(f"  [green]DRY-RUN:[/green] {res.get('detail')}")
                history.append(f"Step {step} (dry-run): {ground_method}")
                # In dry-run, stop after previewing unless we want multi-step simulation
                finished = True
                break
            else:
                console.print(f"  [green]Executed ({res.get('method')}):[/green] {res.get('detail')}")
                history.append(f"Step {step}: {ground_method} -> {res.get('detail')}")
                await asyncio.sleep(cfg.agent.step_delay_ms / 1000.0)
        if not finished:
            console.print(
                f"\n[bold yellow]STOPPED:[/bold yellow] Reached max_steps ({cfg.agent.max_steps}) before finishing."
            )
    finally:
        await client.close()
