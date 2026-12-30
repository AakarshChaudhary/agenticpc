from __future__ import annotations

import asyncio
import json
import uuid
from typing import Any, Callable, Optional
import websockets

from .protocol import CaptureData, UiTreeData


class NativeWinClient:
    def __init__(self, url: str = "ws://127.0.0.1:8765") -> None:
        self.url = url
        self._ws: Optional[websockets.ClientConnection] = None
        self._pending: dict[str, asyncio.Future[dict[str, Any]]] = {}
        self._recv_task: Optional[asyncio.Task[None]] = None
        self.aborted = False
        self.on_abort: Optional[Callable[[str], None]] = None

    async def connect(self) -> None:
        self._ws = await websockets.connect(
            self.url, max_size=64 * 1024 * 1024, proxy=None
        )
        self._recv_task = asyncio.create_task(self._recv_loop())

    async def close(self) -> None:
        if self._recv_task:
            self._recv_task.cancel()
        if self._ws:
            await self._ws.close()

    async def _recv_loop(self) -> None:
        assert self._ws is not None
        try:
            async for raw in self._ws:
                msg = json.loads(raw)
                if msg.get("type") == "abort_event":
                    self.aborted = True
                    reason = msg.get("reason", "Kill switch triggered")
                    if self.on_abort:
                        self.on_abort(reason)
                    continue
                req_id = msg.get("id")
                if req_id and req_id in self._pending:
                    fut = self._pending.pop(req_id)
                    if not fut.done():
                        fut.set_result(msg)
        except asyncio.CancelledError:
            pass

    async def _request(self, payload: dict[str, Any]) -> dict[str, Any]:
        if self._ws is None:
            raise RuntimeError("WebSocket not connected")
        req_id = str(uuid.uuid4())
        payload["id"] = req_id
        fut: asyncio.Future[dict[str, Any]] = asyncio.get_running_loop().create_future()
        self._pending[req_id] = fut
        await self._ws.send(json.dumps(payload))
        resp = await asyncio.wait_for(fut, timeout=30.0)
        if resp.get("type") == "error":
            raise RuntimeError(resp.get("error", "Unknown native-win error"))
        return resp

    async def ping(self) -> None:
        await self._request({"type": "ping"})

    async def reset_abort(self) -> None:
        self.aborted = False
        await self._request({"type": "reset_abort"})

    async def get_screen_info(self) -> dict[str, Any]:
        resp = await self._request({"type": "get_screen_info"})
        return resp["data"]

    async def capture_screen(self, fmt: str = "jpeg") -> CaptureData:
        resp = await self._request({"type": "capture_screen", "format": fmt})
        return CaptureData.model_validate(resp["data"])

    async def get_ui_tree(
        self, max_elements: int = 120, desktop: bool = False, background_mode: bool = False
    ) -> UiTreeData:
        resp = await self._request(
            {
                "type": "get_ui_tree",
                "max_elements": max_elements,
                "desktop": desktop,
                "background_mode": background_mode,
            }
        )
        return UiTreeData.model_validate(resp["data"])

    async def execute_action(self, action: dict[str, Any], dry_run: bool = False) -> dict[str, Any]:
        resp = await self._request(
            {"type": "execute_action", "action": action, "dry_run": dry_run}
        )
        return resp["data"]

    async def get_clipboard(self) -> str:
        resp = await self._request({"type": "get_clipboard"})
        return str(resp.get("text", ""))

    async def set_clipboard(self, text: str) -> None:
        await self._request({"type": "set_clipboard", "text": text})
