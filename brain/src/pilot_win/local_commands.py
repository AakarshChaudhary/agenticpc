from __future__ import annotations

import re
from typing import Any, Optional

_APP_ALIASES: dict[str, str] = {
    "chrome": "chrome",
    "google chrome": "chrome",
    "क्रोम": "chrome",
    "गूगल क्रोम": "chrome",
    "edge": "edge",
    "microsoft edge": "edge",
    "एज": "edge",
    "brave": "brave",
    "brave browser": "brave",
    "firefox": "firefox",
    "mozilla firefox": "firefox",
    "notepad": "notepad",
    "notes": "notepad",
    "textedit": "notepad",
    "नोटपैड": "notepad",
    "calculator": "calculator",
    "calc": "calculator",
    "कैलकुलेटर": "calculator",
    "files": "files",
    "explorer": "files",
    "file explorer": "files",
    "finder": "files",
    "फाइल एक्सप्लोरर": "files",
    "फ़ाइल एक्सप्लोरर": "files",
    "vscode": "vscode",
    "vs code": "vscode",
    "vs-code": "vscode",
    "visual studio code": "vscode",
    "वीएस कोड": "vscode",
    "word": "word",
    "microsoft word": "word",
    "excel": "excel",
    "microsoft excel": "excel",
    "powerpoint": "powerpoint",
    "power point": "powerpoint",
    "microsoft powerpoint": "powerpoint",
    "outlook": "outlook",
    "microsoft outlook": "outlook",
    "slack": "slack",
    "spotify": "spotify",
    "terminal": "terminal",
    "windows terminal": "terminal",
    "टर्मिनल": "terminal",
    "cmd": "cmd",
    "command prompt": "cmd",
    "कमांड प्रॉम्प्ट": "cmd",
    "सीएमडी": "cmd",
    "powershell": "powershell",
    "windows powershell": "powershell",
    "paint": "paint",
    "ms paint": "paint",
    "mspaint": "paint",
    "पेंट": "paint",
    "taskmanager": "taskmanager",
    "task manager": "taskmanager",
    "snippingtool": "snippingtool",
    "snipping tool": "snippingtool",
    "vlc": "vlc",
    "whatsapp": "whatsapp",
    "teams": "teams",
    "microsoft teams": "teams",
    "settings": "settings",
    "system settings": "settings",
    "सेटिंग्स": "settings",
    "android studio": "androidstudio",
    "androidstudio": "androidstudio",
}

_ACTIVE_WORDS = {
    "active",
    "current",
    "foreground",
    "this",
    "this one",
    "it",
    "this window",
    "current window",
    "active window",
    "this app",
    "current app",
    "isko",
    "isse",
    "ise",
    "is window",
    "yeh window",
    "ye window",
    "is app",
    "इसे",
    "इसको",
    "इस विंडो",
    "यह विंडो",
}


def _clean_utterance(text: str) -> str:
    s = text.strip().lower()
    s = re.sub(r"[.!?।]+$", "", s).strip()
    s = re.sub(r"\s+", " ", s)
    s = re.sub(r"^(?:(?:hey jiwa|jiwa|pilot|bhai|please|zara|ab|अभी|भाई|जरा)[, ]+)+", "", s)
    s = re.sub(r"(?:,? please)$", "", s).strip()
    return s


def _resolve_app(raw: str) -> Optional[str]:
    s = raw.strip().lower()
    s = re.sub(r"^(?:the|my)\s+", "", s)
    s = re.sub(r"(?:\s+ki|\s+की)?\s+(?:window|विंडो|app|ऐप)$", "", s).strip()
    if s in _APP_ALIASES:
        return _APP_ALIASES[s]
    return None


def _resolve_window_target(raw: str) -> Optional[str]:
    s = raw.strip().lower()
    if s in _ACTIVE_WORDS:
        return "active"
    return _resolve_app(s)


def match_local_command(goal: str) -> Optional[tuple[dict[str, Any], str]]:
    """Match a complete, unambiguous desktop command for instant local execution
    (English, Hindi, Hinglish) without an LLM roundtrip.

    Returns `(native_action_payload, description)` or `None` if Gemini planning is needed.
    """
    if not goal or len(goal) > 240:
        return None
    s = _clean_utterance(goal)
    if not s:
        return None

    # Never intercept multi-step or typing/search commands
    if re.search(r"\b(?:type|write|search|dictate|likho|खोजो|लिखो|and then|aur phir)\b", s):
        return None

    # 1. Quick browser / scroll commands
    if re.fullmatch(r"(?:scroll down|page down|neeche scroll karo|नीचे स्क्रॉल करो)", s):
        return (
            {"action": "scroll", "x": 0, "y": 0, "delta_x": 0, "delta_y": -5, "center": True},
            "Local: scroll down",
        )
    if re.fullmatch(r"(?:scroll up|page up|upar scroll karo|ऊपर स्क्रॉल करो)", s):
        return (
            {"action": "scroll", "x": 0, "y": 0, "delta_x": 0, "delta_y": 5, "center": True},
            "Local: scroll up",
        )
    if re.fullmatch(r"(?:(?:open )?(?:a )?new tab|naya tab(?: kholo| open karo)?|नया टैब(?: खोलो)?)", s):
        return ({"action": "hotkey", "keys": ["ctrl", "t"]}, "Local: new tab (Ctrl+T)")
    if re.fullmatch(r"(?:close (?:this |the )?tab|tab band karo|टैब बंद करो)", s):
        return ({"action": "hotkey", "keys": ["ctrl", "w"]}, "Local: close tab (Ctrl+W)")
    if re.fullmatch(r"(?:reload|refresh)(?: (?:the |this )?page)?", s):
        return ({"action": "hotkey", "keys": ["ctrl", "r"]}, "Local: reload (Ctrl+R)")
    if re.fullmatch(r"(?:go back|back|peeche jao|पीछे जाओ)", s):
        return ({"action": "hotkey", "keys": ["alt", "left"]}, "Local: back (Alt+Left)")
    if re.fullmatch(r"(?:go forward|forward|aage jao)", s):
        return ({"action": "hotkey", "keys": ["alt", "right"]}, "Local: forward (Alt+Right)")

    # 2. Side-by-side window layout
    s_norm = (
        s.replace("बाईं", "left")
        .replace("बाएं", "left")
        .replace("लेफ्ट", "left")
        .replace("दाईं", "right")
        .replace("दाएं", "right")
        .replace("राइट", "right")
    )
    s_norm = re.sub(r"\b(?:baayi|baye|baaye|baayen)\b", "left", s_norm)
    s_norm = re.sub(r"\b(?:daayi|daye|daaye|daayen)\b", "right", s_norm)

    if re.fullmatch(
        r"(?:(?:put |show |arrange )?(?:both(?: windows)?|them|these two) side by side|(?:in )?dono(?: ko)? side by side (?:laga do|lagao|rakho|kar do))",
        s_norm,
    ):
        return (
            {
                "action": "window_control",
                "operation": "side_by_side",
                "target": "active",
                "target2": None,
            },
            "Local: arrange active + previous window side by side",
        )

    m_sbs = re.fullmatch(
        r"(?:(?:put|arrange|tile|split|place|show)\s+)?(.+?)\s+(?:and|aur|और|&|\+)\s+(.+?)\s+(?:ko\s+)?(?:side by side|next to each other|in split screen|saath mein)(?:\s+(?:laga do|lagao|rakho|kar do|लगा दो|लगाओ|रखो))?",
        s_norm,
    )
    if m_sbs:
        a1 = _resolve_app(m_sbs.group(1))
        a2 = _resolve_app(m_sbs.group(2))
        if a1 and a2 and a1 != a2:
            return (
                {
                    "action": "window_control",
                    "operation": "side_by_side",
                    "target": a1,
                    "target2": a2,
                },
                f"Local: arrange {a1} and {a2} side by side",
            )

    # 3. Single window close / minimize / maximize / restore
    m_win_en = re.fullmatch(r"(close|minimi[sz]e|maximi[sz]e|restore)\s+(.+)", s_norm)
    m_win_hi = re.fullmatch(
        r"(.+?)\s+(?:ko |को )?(band|close|minimi[sz]e|maximi[sz]e|restore|बंद)(?:\s+(?:kar do|kar de|karo|कर दो|कर दे|करो))?",
        s_norm,
    )
    if m_win_en or m_win_hi:
        op_raw = m_win_en.group(1) if m_win_en else m_win_hi.group(2)
        tgt_raw = m_win_en.group(2) if m_win_en else m_win_hi.group(1)
        tgt = _resolve_window_target(tgt_raw)
        if tgt:
            op = (
                op_raw.replace("band", "close")
                .replace("बंद", "close")
                .replace("ise", "ize")
            )
            return (
                {"action": "window_control", "operation": op, "target": tgt},
                f"Local: {op} {tgt}",
            )

    # 4. Snap left / right
    m_snap = re.fullmatch(
        r"(?:(?:snap|move|put|drag|dock|shift)\s+)?(?:(.+?)\s+)?(?:(?:to|on|onto)\s+)?(?:the\s+)?(left|right)(?:\s+(?:side|half))?(?:\s+(?:of (?:the )?screen|mein|me|par|pe|में|पर))?(?:\s+(?:laga ?(?:do|de)|lagao|kar ?(?:do|de)|rakho|rakh do|लगा ?(?:दो|दे)|लगाओ|रख दो))?",
        s_norm,
    )
    if m_snap:
        subj = (m_snap.group(1) or "").strip()
        subj = re.sub(r"\s+(?:ko|को|to|on|onto)$", "", subj).strip()
        tgt = _resolve_window_target(subj) if subj else "active"
        if tgt:
            op = f"snap_{m_snap.group(2)}"
            return (
                {"action": "window_control", "operation": op, "target": tgt},
                f"Local: {op} {tgt}",
            )

    # 5. Direct app launch (English + Hindi/Hinglish)
    m_open_en = re.fullmatch(r"(?:open|launch|start|switch to|focus)\s+(.+)", s)
    m_open_hi = re.fullmatch(
        r"(.+?)\s+(?:ko\s+)?(?:kholo|khol do|khol de|open karo|open kar do|खोलो|खोल दो|खोल दे)",
        s,
    )
    if m_open_en or m_open_hi:
        app_raw = (m_open_en.group(1) if m_open_en else m_open_hi.group(1)).strip()
        app_key = _resolve_app(app_raw)
        if app_key:
            return (
                {"action": "launch_app", "name": app_key},
                f"Local: launch {app_key}",
            )

    return None
