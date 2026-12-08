"""INV-11 and an end-to-end call for sculta-texture's MCP server (spec FORMA-0001).

Run: python3 tests/e2e/test_texture_mcp.py (or pytest). Needs tiktoken and a built
sculta-texture (SCULTA_TEXTURE_BIN, else target/release, else target/debug).
"""

from __future__ import annotations

import base64
import json
import os
import pathlib
import shutil
import sys
import tempfile

E2E_DIR = pathlib.Path(__file__).resolve().parent
if str(E2E_DIR) not in sys.path:
    sys.path.insert(0, str(E2E_DIR))

import helpers as h  # noqa: E402

FIXTURES = h.REPO_ROOT / "crates" / "sculta-texture" / "tests" / "fixtures"
TOOLS_LIST_BUDGET = 400


def find_bin() -> pathlib.Path:
    for cand in (
        os.environ.get("SCULTA_TEXTURE_BIN"),
        h.REPO_ROOT / "target" / "release" / "sculta-texture",
        h.REPO_ROOT / "target" / "debug" / "sculta-texture",
    ):
        if cand and pathlib.Path(cand).is_file():
            return pathlib.Path(cand)
    raise h.SkipNotBuilt("sculta-texture is not built (cargo build -p sculta-texture)")


def test_tools_list_fits_the_token_budget() -> None:
    with h.McpClient([find_bin(), "--mcp"]) as c:
        c.initialize()
        tools = c.request("tools/list")["result"]["tools"]
    assert [t["name"] for t in tools] == ["texture_eval"]
    tokens = h.count_o200k_tokens(tools)
    assert tokens <= TOOLS_LIST_BUDGET, f"tools/list is {tokens} o200k tokens (budget {TOOLS_LIST_BUDGET})"


def test_spec_fits_the_token_budget() -> None:
    proc = h.run_cmd([str(find_bin()), "spec"])
    tokens = h.count_o200k_tokens(proc.stdout)
    assert tokens <= TOOLS_LIST_BUDGET, f"'sculta-texture spec' is {tokens} o200k tokens (budget {TOOLS_LIST_BUDGET})"


def test_texture_eval_writes_glb_and_returns_preview() -> None:
    work = pathlib.Path(tempfile.mkdtemp(prefix="sculta-texture-e2e-", dir=h.REPO_ROOT / "target"))
    try:
        shutil.copy(FIXTURES / "base.png", work / "base.png")
        with h.McpClient([find_bin(), "--mcp", "--root", str(work)], cwd=work) as c:
            c.initialize()
            reply = c.request(
                "tools/call",
                {
                    "name": "texture_eval",
                    "arguments": {
                        "code": 'a = box(1,1,1) | mat("stone", color=(1,1,1))',
                        "textures": {"materials": {"stone": {"base": "base.png", "tile": 0.5}}},
                        "out": ["a.glb", "a.png"],
                        "size": 64,
                    },
                },
            )["result"]
            assert reply["isError"] is False, reply
            text, image = reply["content"]
            assert "stone: base, box tile 0.5, 6 faces" in text["text"], text["text"]
            assert image["mimeType"] == "image/png"
            assert base64.b64decode(image["data"]).startswith(b"\x89PNG")
            assert (work / "a.glb").is_file() and (work / "a.png").is_file()

            outside = c.request(
                "tools/call",
                {
                    "name": "texture_eval",
                    "arguments": {"code": "a = box(1,1,1)", "textures": {}, "out": ["../escape.glb"]},
                },
            )["result"]
            assert outside["isError"] is True
            assert "outside the allowed --root" in outside["content"][0]["text"]
            assert not (work.parent / "escape.glb").exists()
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    failed = 0
    for name, fn in list(globals().items()):
        if name.startswith("test_") and callable(fn):
            try:
                fn()
                print(f"ok   {name}")
            except h.SkipNotBuilt as e:
                print(f"skip {name}: {e}")
            except Exception as e:  # noqa: BLE001 - report every failure, then exit non-zero
                failed += 1
                print(f"FAIL {name}: {e!r}")
    sys.exit(1 if failed else 0)
