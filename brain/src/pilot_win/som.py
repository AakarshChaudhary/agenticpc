from __future__ import annotations

import base64
import io
from PIL import Image, ImageDraw, ImageFont

from .protocol import CaptureData, UiElement

# High-contrast cycling palette for Set-of-Mark badges
_PALETTE = [
    (220, 38, 38),    # red
    (37, 99, 235),    # blue
    (22, 163, 74),    # green
    (147, 51, 234),   # purple
    (234, 88, 12),    # orange
    (13, 148, 136),   # teal
]


def render_som(
    capture: CaptureData, elements: list[UiElement], max_width: int = 1280
) -> tuple[bytes, str]:
    """Draw Set-of-Mark bounding boxes & IDs onto the screenshot and build a compact element table."""
    raw = base64.b64decode(capture.image_base64)
    img = Image.open(io.BytesIO(raw)).convert("RGB")
    draw = ImageDraw.Draw(img)
    font = ImageFont.load_default()

    vx = capture.virtual_x
    vy = capture.virtual_y
    lines: list[str] = []

    for idx, el in enumerate(elements):
        color = _PALETTE[idx % len(_PALETTE)]
        x1 = max(0, el.rect.left - vx)
        y1 = max(0, el.rect.top - vy)
        x2 = min(img.width - 1, el.rect.right - vx)
        y2 = min(img.height - 1, el.rect.bottom - vy)
        if x2 <= x1 or y2 <= y1:
            continue

        draw.rectangle([x1, y1, x2, y2], outline=color, width=2)

        label = str(el.id)
        tb = draw.textbbox((0, 0), label, font=font)
        tw = tb[2] - tb[0] + 6
        th = tb[3] - tb[1] + 4
        bx = x1
        by = max(0, y1 - th)
        draw.rectangle([bx, by, bx + tw, by + th], fill=color)
        draw.text((bx + 3, by + 2), label, fill=(255, 255, 255), font=font)

        name_clean = el.name.replace("\n", " ").strip()
        if len(name_clean) > 60:
            name_clean = name_clean[:57] + "..."
        flags = []
        if not el.is_enabled:
            flags.append("disabled")
        if el.supports_invoke:
            flags.append("invoke")
        if el.supports_value:
            flags.append("value")
        flag_str = f" ({','.join(flags)})" if flags else ""
        lines.append(
            f"[{el.id}] {el.control_type} \"{name_clean}\" @({el.center[0]},{el.center[1]}){flag_str}"
        )

    if max_width > 0 and img.width > max_width:
        new_h = max(1, round(img.height * (max_width / img.width)))
        img = img.resize((max_width, new_h), Image.Resampling.BILINEAR)

    out = io.BytesIO()
    img.save(out, format="JPEG", quality=72)
    return out.getvalue(), "\n".join(lines)


def crop_around(
    capture: CaptureData, phys_x: int, phys_y: int, box_size: int = 320
) -> tuple[bytes, int, int, int, int]:
    """Crop a box_size x box_size region centered on (phys_x, phys_y) in physical coordinates.

    Returns (jpeg_bytes, crop_phys_x1, crop_phys_y1, crop_w, crop_h).
    """
    raw = base64.b64decode(capture.image_base64)
    img = Image.open(io.BytesIO(raw)).convert("RGB")

    ix = phys_x - capture.virtual_x
    iy = phys_y - capture.virtual_y
    half = box_size // 2

    x1 = max(0, ix - half)
    y1 = max(0, iy - half)
    x2 = min(img.width, ix + half)
    y2 = min(img.height, iy + half)

    crop = img.crop((x1, y1, x2, y2))
    out = io.BytesIO()
    crop.save(out, format="JPEG", quality=92)
    return out.getvalue(), capture.virtual_x + x1, capture.virtual_y + y1, crop.width, crop.height
