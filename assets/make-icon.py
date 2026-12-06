# /// script
# requires-python = ">=3.10"
# dependencies = ["pillow>=10,<13", "resvg-py>=0.2,<1"]
# ///
"""Run with 'uv run make-icon.py' after editing capture-studio.svg (not needed to build the app)."""
from io import BytesIO
from pathlib import Path

from PIL import Image
from resvg_py import svg_to_bytes

base = Path(__file__).resolve().parent / "capture-studio.svg"
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
with Image.open(BytesIO(svg_to_bytes(svg_path=str(base), width=512, height=512))) as rendered:
    icon = rendered.convert("RGBA")
    icon.save(base.with_suffix(".ico"), sizes=[(s, s) for s in sizes])
    icon.resize((96, 96), Image.Resampling.LANCZOS).save(base.with_suffix(".png"))
