from __future__ import annotations

import asyncio
import time
from rich.console import Console
from rich.panel import Panel

from .config import AppConfig
from .gemini_client import GeminiBrain
from .grounding import resolve_action_payload
from .local_commands import match_local_command
from .loop_guard import LoopGuard, wait_for_screen_settle
from .safety import check_safety
from .som import render_som
from .ws_client import NativeWinClient

console = Console()


async def run_task(
    goal: str,
    cfg: AppConfig,
    background: bool = False,
) -> None:
    ws_url = f"ws://{cfg.server.host}:{cfg.server.port}"
    client = NativeWinClient(ws_url)
    brain = GeminiBrain(api_key=cfg.gemini_api_key, cfg=cfg.gemini)

    def _on_abort(reason: str) -> None:
        console.print(f"\n[bold red]KILL SWITCH:[/bold red] {reason}")

    client.on_abort = _on_abort

    await client.connect()
    await client.reset_abort()

    console.print(
        Panel(
            f"Goal: [bold]{goal}[/bold]\n"
            f"Mode: [bold red]LIVE[/bold red] | Model: [cyan]{cfg.gemini.planner_model}[/cyan] | "
            f"Background: {background}\n"
            f"Emergency Stop: Double-tap [bold]Esc[/bold] at any time.",
            title="Pilot (Gemini)",
        )
    )

    history: list[str] = []
    guard = LoopGuard()
    finished = False

    try:
        # Fast-path: deterministic local commands (app launch, window control, quick hotkeys)
        local_hit = match_local_command(goal)
        if local_hit is not None:
            payload, desc = local_hit
            console.print(f"\n[bold cyan]Fast-Path[/bold cyan]: [magenta]{desc}[/magenta]")
            if payload.get("action") == "scroll" and payload.pop("center", False):
                info = await client.get_screen_info()
                payload["x"] = info.get("virtual_x", 0) + info.get("virtual_width", 1920) // 2
                payload["y"] = info.get("virtual_y", 0) + info.get("virtual_height", 1080) // 2
            res = await client.execute_action(payload)
            console.print(f"  [green]Executed ({res.get('method')}):[/green] {res.get('detail')}")
            console.print(f"[bold green]DONE:[/bold green] {desc}")
            return

        for step in range(1, cfg.agent.max_steps + 1):
            if client.aborted:
                console.print("[bold red]Stopping loop due to kill switch.[/bold red]")
                finished = True
                break

            async def _timed_capture():
                t0 = time.perf_counter()
                res = await client.capture_screen(fmt="jpeg")
                return res, (time.perf_counter() - t0) * 1000.0

            async def _timed_uia():
                t0 = time.perf_counter()
                res = await client.get_ui_tree(
                    max_elements=cfg.agent.max_ui_elements,
                    background_mode=background,
                )
                return res, (time.perf_counter() - t0) * 1000.0

            (capture, capture_ms), (ui_tree, uia_ms) = await asyncio.gather(
                _timed_capture(),
                _timed_uia(),
            )

            som_jpeg, element_table = render_som(
                capture, ui_tree.elements, max_width=cfg.gemini.max_image_width
            )

            llm_t0 = time.perf_counter()
            batch = await asyncio.to_thread(
                brain.plan_next_batch,
                goal,
                ui_tree.window_title,
                element_table,
                som_jpeg,
                history,
            )
            llm_ms = (time.perf_counter() - llm_t0) * 1000.0

            console.print(f"\n[bold cyan]Step {step}/{cfg.agent.max_steps}[/bold cyan]")
            console.print(
                f"  [dim]Timing: capture_ms={capture_ms:.0f} uia_ms={uia_ms:.0f} llm_ms={llm_ms:.0f}[/dim]"
            )
            console.print(f"  Thought: {batch.thought} ({len(batch.actions)} action(s))")

            batch_executed = False
            last_action = batch.actions[-1]
            batch_notes: list[str] = []

            for idx, action in enumerate(batch.actions[:6]):
                if client.aborted:
                    console.print("[bold red]Stopping loop due to kill switch.[/bold red]")
                    finished = True
                    break

                if action.action_type == "done":
                    if not batch_executed and step == 1:
                        ver = await asyncio.to_thread(
                            brain.verify_goal_done, goal, ui_tree.window_title, som_jpeg
                        )
                        if not ver.is_done:
                            console.print(f"  [yellow]Done rejected by verifier:[/yellow] {ver.reason}")
                            history.append(
                                f"Step {step}: DONE_REJECTED ({ver.reason}). Continue until visibly complete."
                            )
                            break
                    console.print(f"[bold green]DONE:[/bold green] {action.final_message or 'Goal completed.'}")
                    finished = True
                    break

                if action.action_type == "fail":
                    console.print(f"[bold red]FAILED:[/bold red] {action.final_message or 'Cannot complete goal.'}")
                    finished = True
                    break

                if action.action_type == "wait":
                    console.print("  Waiting 0.8s for UI to settle...")
                    batch_notes.append("wait")
                    await asyncio.sleep(0.8)
                    break

                allowed_loop, loop_msg = guard.check_before_action(action, capture.frame_hash)
                if not allowed_loop:
                    console.print(f"  [bold yellow]Loop Guard:[/bold yellow] {loop_msg}")
                    history.append(f"Step {step}: {loop_msg}")
                    if guard.should_abort_stale():
                        console.print("[bold red]ABORTED:[/bold red] Agent stuck in repetitive no-op loop.")
                        finished = True
                    break

                try:
                    payload, ground_method = await asyncio.to_thread(
                        resolve_action_payload,
                        action,
                        capture,
                        ui_tree.elements,
                        brain,
                        cfg.gemini.crop_verify,
                        background,
                    )
                except ValueError as err:
                    console.print(f"  [yellow]Grounding error:[/yellow] {err}")
                    history.append(f"Step {step}: GROUNDING_ERROR ({err})")
                    break
                console.print(f"  [{idx + 1}] Grounding: [magenta]{ground_method}[/magenta]")

                allowed, safety_msg = check_safety(action, cfg.safety)
                if not allowed:
                    console.print(f"  [yellow]Skipped:[/yellow] {safety_msg}")
                    history.append(f"Step {step}: BLOCKED ({safety_msg})")
                    finished = True
                    break

                res = await client.execute_action(payload)
                console.print(f"  [green]Executed ({res.get('method')}):[/green] {res.get('detail')}")
                batch_executed = True
                last_action = action
                batch_notes.append(f"{ground_method} -> {res.get('detail')}")
                # Stop the batch after window/dialog-opening actions or hotkeys
                # so the next turn observes the newly opened UI before typing.
                if action.action_type in ("launch_app", "window_control"):
                    break
                if action.action_type == "hotkey":
                    keys_l = {k.lower() for k in (action.keys or [])}
                    if keys_l & {"win", "super", "cmd", "alt", "enter", "return"} or (
                        "ctrl" in keys_l and bool(keys_l & {"t", "n", "w", "o", "l"})
                    ):
                        break
                if idx + 1 < len(batch.actions[:6]):
                    await asyncio.sleep(0.04)

            if finished:
                break

            if batch_executed:
                max_wait = max(
                    cfg.agent.step_delay_ms,
                    450 if last_action.action_type == "hotkey" else 200,
                )
                settled = await wait_for_screen_settle(
                    client, capture.frame_hash, min_wait_ms=50, max_wait_ms=max_wait
                )
                changed, note = guard.record_after_action(
                    last_action, capture.frame_hash, settled.frame_hash
                )
                summary = " ; ".join(batch_notes)
                if not changed:
                    console.print(f"  [yellow]{note}[/yellow]")
                    history.append(f"Step {step}: {summary} | {note}")
                    if guard.should_abort_stale():
                        console.print(
                            "[bold red]ABORTED:[/bold red] Too many consecutive actions with no screen change."
                        )
                        finished = True
                        break
                else:
                    history.append(f"Step {step}: {summary}")
            elif batch_notes:
                history.append(f"Step {step}: {' ; '.join(batch_notes)}")
        if not finished:
            console.print(
                f"\n[bold yellow]STOPPED:[/bold yellow] Reached max_steps ({cfg.agent.max_steps}) before finishing."
            )
    finally:
        await client.close()
