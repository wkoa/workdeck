#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Deterministically render GitHub-native visual Roadmap artifacts from docs/roadmap.json.

Generates:
  - docs/assets/roadmap.svg  (Dual-theme Light/Dark GitHub-safe pure vector SVG dashboard)
  - docs/ROADMAP.md          (Visual SVG + Mermaid flowchart + detailed stage & gate tracker)

Usage:
  python3 scripts/render_roadmap.py          # Render/update artifacts
  python3 scripts/render_roadmap.py --check  # Fail non-zero if artifacts are out of sync (CI gate)
"""

from __future__ import annotations

import argparse
import html
import json
import pathlib
import sys
from typing import Any

ROOT = pathlib.Path(__file__).resolve().parent.parent
DATA_PATH = ROOT / "docs" / "roadmap.json"
SVG_PATH = ROOT / "docs" / "assets" / "roadmap.svg"
MD_PATH = ROOT / "docs" / "ROADMAP.md"


def esc(value: str) -> str:
    return html.escape(str(value), quote=True)


def status_token(status: str) -> tuple[str, str]:
    if status == "done":
        return ("var(--ok)", "var(--ok-bg)")
    if status == "current":
        return ("var(--primary)", "var(--primary-bg)")
    return ("var(--warn)", "var(--warn-bg)")


def render_svg(data: dict[str, Any]) -> str:
    stages: list[dict[str, Any]] = data["stages"]
    gates: list[dict[str, Any]] = data["self_use_gates"]
    done_gates = sum(1 for g in gates if g.get("done"))
    total_gates = len(gates)
    pct = int(data["overall_self_use_pct"])

    width = 1160
    height = 612

    lines: list[str] = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" role="img" aria-label="{esc(data["project"])} Roadmap ({pct}%)">',
        "  <title>" + esc(f'{data["project"]} Visual Roadmap — {pct}%') + "</title>",
        "  <style>",
        "    :root {",
        "      --bg: #ffffff;",
        "      --card: #f6f8fa;",
        "      --border: #d0d7de;",
        "      --fg: #1f2328;",
        "      --muted: #59636e;",
        "      --track: #eaeef2;",
        "      --primary: #0969da;",
        "      --primary-bg: #ddf4ff;",
        "      --ok: #1a7f37;",
        "      --ok-bg: #dafbe1;",
        "      --warn: #9a6700;",
        "      --warn-bg: #fff8c5;",
        "    }",
        "    @media (prefers-color-scheme: dark) {",
        "      :root {",
        "        --bg: #0d1117;",
        "        --card: #161b22;",
        "        --border: #30363d;",
        "        --fg: #e6edf3;",
        "        --muted: #8b949e;",
        "        --track: #21262d;",
        "        --primary: #58a6ff;",
        "        --primary-bg: #13233a;",
        "        --ok: #3fb950;",
        "        --ok-bg: #122d1d;",
        "        --warn: #d29922;",
        "        --warn-bg: #2f2511;",
        "      }",
        "    }",
        "    text { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Microsoft YaHei', Helvetica, Arial, sans-serif; }",
        "    .mono { font-family: ui-monospace, SFMono-Regular, 'SF Mono', Menlo, Consolas, monospace; }",
        "  </style>",
        f'  <rect x="0.5" y="0.5" width="{width - 1}" height="{height - 1}" rx="16" fill="var(--bg)" stroke="var(--border)" stroke-width="1"/>',
        "",
        "  <!-- Header -->",
        f'  <text x="32" y="42" font-size="22" font-weight="700" fill="var(--fg)">{esc(data["project"])} · Roadmap</text>',
        f'  <text x="32" y="66" font-size="13" fill="var(--muted)">{esc(data["north_star"])}</text>',
        "",
        "  <!-- Top-Right Overall Pill -->",
        '  <rect x="812" y="20" width="316" height="52" rx="10" fill="var(--primary-bg)" stroke="var(--primary)" stroke-opacity="0.45"/>',
        f'  <text x="830" y="42" font-size="12" font-weight="600" fill="var(--primary)">当前位置 · {esc(data["current_stage_id"].upper())}</text>',
        f'  <text x="830" y="61" font-size="12" fill="var(--fg)">自用达标 <tspan class="mono" font-weight="700">{pct}%</tspan> · 门槛 <tspan class="mono" font-weight="700">{done_gates}/{total_gates}</tspan> · 包 <tspan class="mono">{esc(data["engineering_release"])}</tspan></text>',
        "",
        '  <line x1="32" y1="88" x2="1128" y2="88" stroke="var(--border)" stroke-width="1"/>',
        "",
        "  <!-- 5-Stage Pipeline -->",
        '  <text x="32" y="114" font-size="13" font-weight="700" fill="var(--fg)">路线图五阶段进度（Stage 1 → Stage 5）</text>',
        f'  <text x="1128" y="114" text-anchor="end" font-size="12" class="mono" fill="var(--muted)">{esc(data["stage_units_completed"])} 阶段 · 更新于 {esc(data["updated_at"])}</text>',
    ]

    # 5 stage cards across x=32..1128 (total width 1096, 5 cards -> 208px wide, 14px gap)
    card_w = 208
    gap = 14
    card_y = 128
    card_h = 114

    for idx, stage in enumerate(stages):
        x = 32 + idx * (card_w + gap)
        color, bg = status_token(stage["status"])
        is_current = stage["id"] == data["current_stage_id"]
        stroke = color if is_current else "var(--border)"
        stroke_w = "2" if is_current else "1"
        card_fill = bg if is_current else "var(--card)"
        spct = int(stage["pct"])
        bar_w = int(round((card_w - 28) * (spct / 100.0)))

        # Connector arrow between cards
        if idx < len(stages) - 1:
            ax = x + card_w + 2
            ay = card_y + card_h // 2
            lines.append(
                f'  <path d="M {ax} {ay} L {ax + gap - 4} {ay}" stroke="var(--border)" stroke-width="2" stroke-linecap="round"/>'
            )

        lines.extend(
            [
                f'  <rect x="{x}" y="{card_y}" width="{card_w}" height="{card_h}" rx="12" fill="{card_fill}" stroke="{stroke}" stroke-width="{stroke_w}"/>',
                f'  <text x="{x + 14}" y="{card_y + 26}" font-size="14" font-weight="700" class="mono" fill="{color}">{esc(stage["code"])}</text>',
                f'  <rect x="{x + card_w - 86}" y="{card_y + 11}" width="72" height="22" rx="11" fill="{bg}" stroke="{color}" stroke-opacity="0.35"/>',
                f'  <text x="{x + card_w - 50}" y="{card_y + 26}" text-anchor="middle" font-size="11" font-weight="600" fill="{color}">{esc(stage["badge"])}</text>',
                f'  <text x="{x + 14}" y="{card_y + 54}" font-size="14" font-weight="700" fill="var(--fg)">{esc(stage["short"])}</text>',
                f'  <text x="{x + 14}" y="{card_y + 73}" font-size="11" fill="var(--muted)">{esc(stage["short_en"])}</text>',
                f'  <rect x="{x + 14}" y="{card_y + 88}" width="{card_w - 28}" height="8" rx="4" fill="var(--track)"/>',
                f'  <rect x="{x + 14}" y="{card_y + 88}" width="{max(bar_w, 6)}" height="8" rx="4" fill="{color}"/>',
                f'  <text x="{x + card_w - 14}" y="{card_y + 73}" text-anchor="end" font-size="12" font-weight="700" class="mono" fill="{color}">{spct}%</text>',
            ]
        )

        if is_current:
            cx = x + card_w // 2
            lines.extend(
                [
                    f'  <rect x="{cx - 46}" y="{card_y + card_h + 8}" width="92" height="22" rx="11" fill="var(--primary)"/>',
                    f'  <text x="{cx}" y="{card_y + card_h + 23}" text-anchor="middle" font-size="11" font-weight="700" fill="#ffffff">▲ YOU ARE HERE</text>',
                ]
            )

    # Overall weighted bar
    bar_y = 284
    total_bar_w = 1096
    filled_w = int(round(total_bar_w * (pct / 100.0)))
    lines.extend(
        [
            f'  <text x="32" y="{bar_y}" font-size="12" font-weight="600" fill="var(--fg)">{esc(data["current_headline"])}</text>',
            f'  <text x="1128" y="{bar_y}" text-anchor="end" font-size="12" font-weight="700" class="mono" fill="var(--primary)">{pct}%</text>',
            f'  <rect x="32" y="{bar_y + 10}" width="{total_bar_w}" height="10" rx="5" fill="var(--track)"/>',
            f'  <rect x="32" y="{bar_y + 10}" width="{filled_w}" height="10" rx="5" fill="var(--ok)"/>',
            f'  <rect x="{32 + int(total_bar_w * 0.80)}" y="{bar_y + 10}" width="{max(filled_w - int(total_bar_w * 0.80), 0)}" height="10" rx="5" fill="var(--primary)"/>',
            "",
            '  <line x1="32" y1="324" x2="1128" y2="324" stroke="var(--border)" stroke-width="1"/>',
            "",
            "  <!-- 6 Self-Use Gates Grid (2x3) -->",
            f'  <text x="32" y="350" font-size="13" font-weight="700" fill="var(--fg)">「本人每天自用」6 大硬门槛对照（{done_gates} / {total_gates} 已完成）</text>',
        ]
    )

    gate_w = 538
    gate_h = 64
    gate_gap_x = 20
    gate_gap_y = 12
    gate_y0 = 364

    for idx, gate in enumerate(gates):
        col = idx % 2
        row = idx // 2
        gx = 32 + col * (gate_w + gate_gap_x)
        gy = gate_y0 + row * (gate_h + gate_gap_y)
        is_done = bool(gate["done"])
        color = "var(--ok)" if is_done else "var(--warn)"
        bg = "var(--ok-bg)" if is_done else "var(--warn-bg)"
        tag = "✓ 已落地" if is_done else "● 待自用验收"
        pill_w = 74 if is_done else 90
        stroke = "var(--border)" if is_done else color

        lines.extend(
            [
                f'  <rect x="{gx}" y="{gy}" width="{gate_w}" height="{gate_h}" rx="10" fill="var(--card)" stroke="{stroke}" stroke-width="1"/>',
                f'  <circle cx="{gx + 22}" cy="{gy + 24}" r="10" fill="{bg}" stroke="{color}" stroke-width="1.2"/>',
                f'  <text x="{gx + 22}" y="{gy + 28}" text-anchor="middle" font-size="11" font-weight="700" class="mono" fill="{color}">{esc(gate["code"])}</text>',
                f'  <text x="{gx + 40}" y="{gy + 28}" font-size="13" font-weight="700" fill="var(--fg)">{esc(gate["title"])}</text>',
                f'  <rect x="{gx + gate_w - pill_w - 12}" y="{gy + 12}" width="{pill_w}" height="22" rx="11" fill="{bg}"/>',
                f'  <text x="{gx + gate_w - pill_w // 2 - 12}" y="{gy + 27}" text-anchor="middle" font-size="11" font-weight="600" fill="{color}">{tag}</text>',
                f'  <text x="{gx + 40}" y="{gy + 49}" font-size="12" fill="var(--muted)">{esc(gate["summary"])}</text>',
            ]
        )

    lines.extend(
        [
            "",
            f'  <text x="32" y="{height - 14}" font-size="11" fill="var(--muted)">Source: docs/roadmap.json · Rendered by scripts/render_roadmap.py (verified in CI)</text>',
            f'  <text x="1128" y="{height - 14}" text-anchor="end" font-size="11" class="mono" fill="var(--muted)">MIT OR Apache-2.0 · wkoa/workdeck</text>',
            "</svg>",
            "",
        ]
    )

    return "\n".join(lines)


def render_markdown(data: dict[str, Any]) -> str:
    stages: list[dict[str, Any]] = data["stages"]
    gates: list[dict[str, Any]] = data["self_use_gates"]
    done_gates = sum(1 for g in gates if g.get("done"))

    lines: list[str] = [
        f'# {data["project"]} · Visual Roadmap',
        "",
        f'> **{data["north_star"]}**  ',
        f'> 当前进度：**{data["current_headline"]}**（工程基线 `{data["engineering_release"]}`，自用门槛 **{done_gates}/{len(gates)}**，更新时间 `{data["updated_at"]}`）',
        "",
        "![Workdeck Visual Roadmap](assets/roadmap.svg)",
        "",
        "---",
        "",
        "## 阶段演进图（Mermaid）",
        "",
        "```mermaid",
        "flowchart LR",
    ]

    for stage in stages:
        node_id = stage["code"]
        label = f'{stage["code"]} {stage["short"]} ({stage["pct"]}% · {stage["badge"]})'
        lines.append(f'    {node_id}["{label}"]')
    chain = " --> ".join(s["code"] for s in stages)
    lines.append(f"    {chain}")
    for stage in stages:
        if stage["status"] == "done":
            lines.append(
                f'    style {stage["code"]} fill:#dafbe1,stroke:#1a7f37,color:#1f2328'
            )
        elif stage["status"] == "current":
            lines.append(
                f'    style {stage["code"]} fill:#ddf4ff,stroke:#0969da,stroke-width:3px,color:#1f2328'
            )
        else:
            lines.append(
                f'    style {stage["code"]} fill:#fff8c5,stroke:#9a6700,color:#1f2328'
            )

    lines.extend(
        [
            "```",
            "",
            "---",
            "",
            f"## 「本人每天自用」6 大硬门槛（{done_gates} / {len(gates)}）",
            "",
        ]
    )

    for gate in gates:
        mark = "x" if gate["done"] else " "
        lines.append(f'- [{mark}] **{gate["code"]} · {gate["title"]}** — {gate["summary"]}')

    lines.extend(
        [
            "",
            "---",
            "",
            "## 各阶段详细交付与剩余项",
            "",
            "| 阶段 | 状态 | 进度 | 已在代码与 CI 中落地 | 剩余事项 |",
            "| --- | --- | :---: | --- | --- |",
        ]
    )

    for stage in stages:
        done_str = "<br>".join(f"• {item}" for item in stage["done"])
        rem_str = (
            "<br>".join(f"• {item}" for item in stage["remaining"])
            if stage["remaining"]
            else "—（已完成）"
        )
        lines.append(
            f'| **{stage["code"]} · {stage["short"]}** | {stage["badge"]} | `{stage["pct"]}%` | {done_str} | {rem_str} |'
        )

    lines.extend(
        [
            "",
            "---",
            "",
            "## 如何保持 Roadmap 与代码同步",
            "",
            "本页面与 `docs/assets/roadmap.svg` 均由 [`docs/roadmap.json`](roadmap.json) 自动生成，并由 GitHub Actions CI 通过 `--check` 强制校验同步：",
            "",
            "```bash",
            "# 每次完成里程碑更新后编辑 docs/roadmap.json，然后运行：",
            "python3 scripts/render_roadmap.py",
            "",
            "# CI 校验（若未重新渲染则报错）：",
            "python3 scripts/render_roadmap.py --check",
            "```",
            "",
        ]
    )

    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Render docs/assets/roadmap.svg and docs/ROADMAP.md from docs/roadmap.json."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify generated files match docs/roadmap.json without modifying disk.",
    )
    args = parser.parse_args()

    data = json.loads(DATA_PATH.read_text(encoding="utf-8"))
    expected_svg = render_svg(data)
    expected_md = render_markdown(data)

    if args.check:
        stale: list[str] = []
        if not SVG_PATH.is_file() or SVG_PATH.read_text(encoding="utf-8") != expected_svg:
            stale.append(str(SVG_PATH.relative_to(ROOT)))
        if not MD_PATH.is_file() or MD_PATH.read_text(encoding="utf-8") != expected_md:
            stale.append(str(MD_PATH.relative_to(ROOT)))
        if stale:
            print(
                "Visual roadmap artifacts are out of sync with docs/roadmap.json: "
                + ", ".join(stale)
                + "\nRun `python3 scripts/render_roadmap.py` to update them.",
                file=sys.stderr,
            )
            return 1
        print("Visual roadmap check passed (docs/assets/roadmap.svg & docs/ROADMAP.md in sync).")
        return 0

    SVG_PATH.parent.mkdir(parents=True, exist_ok=True)
    SVG_PATH.write_text(expected_svg, encoding="utf-8")
    MD_PATH.write_text(expected_md, encoding="utf-8")
    print(f"Rendered {SVG_PATH.relative_to(ROOT)} and {MD_PATH.relative_to(ROOT)} from docs/roadmap.json.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
