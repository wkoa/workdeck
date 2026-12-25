#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Deterministically render GitHub-native dual-layer visual Roadmap artifacts from docs/roadmap.json.

Separates:
  - Track A: Engineering Delivery (Stages S1-S5 & V4.0 engineering gates G40-01..G40-07)
  - Track B: V4.0 Governance & 217-Node Human/Commercial Sign-Off Ledger (V3.2 204 + V4.0 13)

Generates:
  - docs/assets/roadmap.svg  (Dual-theme Light/Dark GitHub-safe pure vector SVG dashboard)
  - docs/ROADMAP.md          (Visual SVG + Mermaid flowchart + detailed dual-track tables)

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


def validate_data(data: dict[str, Any]) -> None:
    track_b = data["track_b"]
    comp = track_b["composition"]
    comp_total = sum(int(item["total"]) for item in comp)
    comp_signed = sum(int(item["signed_off"]) for item in comp)
    declared_total = int(track_b["total_nodes"])
    declared_signed = int(track_b["signed_off_nodes"])
    if comp_total != declared_total:
        raise ValueError(
            f"track_b.composition total ({comp_total}) != track_b.total_nodes ({declared_total})"
        )
    if comp_signed != declared_signed:
        raise ValueError(
            f"track_b.composition signed_off ({comp_signed}) != track_b.signed_off_nodes ({declared_signed})"
        )
    if declared_signed < 0 or declared_signed > declared_total:
        raise ValueError(
            f"track_b.signed_off_nodes ({declared_signed}) out of range 0..={declared_total}"
        )


def render_svg(data: dict[str, Any]) -> str:
    validate_data(data)
    track_a: dict[str, Any] = data["track_a"]
    track_b: dict[str, Any] = data["track_b"]
    stages: list[dict[str, Any]] = track_a["stages"]
    composition: list[dict[str, Any]] = track_b["composition"]
    eng_gates: list[dict[str, Any]] = track_b["engineering_gates_done"]
    blocking_gates: list[dict[str, Any]] = track_b["blocking_real_gates"]
    locked_exts: list[dict[str, Any]] = track_b["locked_extensions"]

    signed_nodes = int(track_b["signed_off_nodes"])
    total_nodes = int(track_b["total_nodes"])
    signed_pct = (signed_nodes / total_nodes * 100.0) if total_nodes > 0 else 0.0
    blocking_done = sum(1 for g in blocking_gates if g.get("done"))
    blocking_total = len(blocking_gates)

    width = 1200
    height = 832

    lines: list[str] = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" role="img" aria-label="{esc(data["project"])} Dual-Layer Roadmap (Track A S1-S5 Ready; Track B {signed_nodes}/{total_nodes} Real Sign-Offs)">',
        "  <title>"
        + esc(
            f'{data["project"]} V4.0 Dual-Layer Roadmap — Track A {track_a["stages_completed"]} Engineering Ready · Track B {signed_nodes}/{total_nodes} Real Sign-Offs'
        )
        + "</title>",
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
        "      --on-primary: #ffffff;",
        "      --ok: #1a7f37;",
        "      --ok-bg: #dafbe1;",
        "      --warn: #9a6700;",
        "      --warn-bg: #fff8c5;",
        "      --lock: #57606a;",
        "      --lock-bg: #eff2f5;",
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
        "        --on-primary: #0d1117;",
        "        --ok: #3fb950;",
        "        --ok-bg: #122d1d;",
        "        --warn: #d29922;",
        "        --warn-bg: #2f2511;",
        "        --lock: #8b949e;",
        "        --lock-bg: #1c2128;",
        "      }",
        "    }",
        "    text { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Microsoft YaHei', Helvetica, Arial, sans-serif; }",
        "    .mono { font-family: ui-monospace, SFMono-Regular, 'SF Mono', Menlo, Consolas, monospace; }",
        "  </style>",
        f'  <rect x="0.5" y="0.5" width="{width - 1}" height="{height - 1}" rx="16" fill="var(--bg)" stroke="var(--border)" stroke-width="1"/>',
        "",
        "  <!-- Header -->",
        f'  <text x="32" y="40" font-size="21" font-weight="700" fill="var(--fg)">{esc(data["project"])} · Dual-Layer Roadmap (V4.0)</text>',
        '  <text x="32" y="63" font-size="12.5" fill="var(--muted)">双轨诚实口径：Track A 工程能力交付与 Track B 217 节点真实人工/商业签收严格分离</text>',
        f'  <text x="32" y="83" font-size="11" class="mono" fill="var(--muted)">Updated {esc(data["updated_at"])} · Release {esc(data["engineering_release"])} · Charter: {esc(data["charter_doc"])}</text>',
        "",
        "  <!-- Top-Right Dual-Track Scoreboard -->",
        '  <rect x="716" y="18" width="220" height="70" rx="10" fill="var(--ok-bg)" stroke="var(--ok)" stroke-opacity="0.5"/>',
        f'  <text x="732" y="38" font-size="11" font-weight="700" fill="var(--ok)">{esc(track_a["pill_label"])}</text>',
        f'  <text x="732" y="59" font-size="15" font-weight="700" fill="var(--fg)">{esc(track_a["pill_headline"])}</text>',
        f'  <text x="732" y="77" font-size="11" fill="var(--muted)">{esc(track_a["pill_meta"])}</text>',
        "",
        '  <rect x="948" y="18" width="220" height="70" rx="10" fill="var(--warn-bg)" stroke="var(--warn)" stroke-opacity="0.75" stroke-width="1.5"/>',
        f'  <text x="964" y="38" font-size="11" font-weight="700" fill="var(--warn)">{esc(track_b["pill_label"])}</text>',
        f'  <text x="964" y="59" font-size="15" font-weight="700" class="mono" fill="var(--fg)">{signed_nodes} / {total_nodes} 已签收</text>',
        f'  <text x="964" y="77" font-size="11" fill="var(--muted)">{esc(track_b["pill_meta"])}</text>',
        "",
        '  <line x1="32" y1="104" x2="1168" y2="104" stroke="var(--border)" stroke-width="1"/>',
        "",
        "  <!-- Track A: Engineering Delivery -->",
        f'  <text x="32" y="132" font-size="13.5" font-weight="700" fill="var(--fg)">{esc(track_a["title"])}</text>',
        f'  <text x="1168" y="132" text-anchor="end" font-size="11.5" class="mono" fill="var(--muted)">Baseline {esc(data["engineering_release"])} · {esc(track_a["stages_completed"])} 阶段代码就绪</text>',
    ]

    # 5 stage cards across x=32..1168 (1136px total: 5 * 216 + 4 * 14 = 1136)
    card_w = 216
    gap = 14
    card_y = 148
    card_h = 130

    for idx, stage in enumerate(stages):
        x = 32 + idx * (card_w + gap)
        color, bg = status_token(stage["status"])
        is_current = stage["id"] == data["current_stage_id"]
        stroke = color if is_current else "var(--border)"
        stroke_w = "2" if is_current else "1"
        card_fill = bg if is_current else "var(--card)"
        spct = int(stage["pct"])
        bar_w = int(round((card_w - 28) * (spct / 100.0)))

        if idx < len(stages) - 1:
            ax = x + card_w + 2
            ay = card_y + card_h // 2
            lines.append(
                f'  <path d="M {ax} {ay} L {ax + gap - 4} {ay}" stroke="var(--border)" stroke-width="2" stroke-linecap="round"/>'
            )

        lines.extend(
            [
                f'  <rect x="{x}" y="{card_y}" width="{card_w}" height="{card_h}" rx="12" fill="{card_fill}" stroke="{stroke}" stroke-width="{stroke_w}"/>',
                f'  <text x="{x + 14}" y="{card_y + 25}" font-size="14" font-weight="700" class="mono" fill="{color}">{esc(stage["code"])}</text>',
                f'  <rect x="{x + card_w - 92}" y="{card_y + 10}" width="78" height="22" rx="11" fill="{bg}" stroke="{color}" stroke-opacity="0.35"/>',
                f'  <text x="{x + card_w - 53}" y="{card_y + 25}" text-anchor="middle" font-size="10.5" font-weight="600" fill="{color}">{esc(stage["badge"])}</text>',
                f'  <text x="{x + 14}" y="{card_y + 52}" font-size="13.5" font-weight="700" fill="var(--fg)">{esc(stage["short"])}</text>',
                f'  <text x="{x + 14}" y="{card_y + 70}" font-size="11" fill="var(--muted)">{esc(stage["short_en"])}</text>',
                f'  <text x="{x + card_w - 14}" y="{card_y + 70}" text-anchor="end" font-size="11.5" font-weight="700" class="mono" fill="{color}">{spct}%</text>',
                f'  <text x="{x + 14}" y="{card_y + 90}" font-size="10.5" fill="var(--muted)">{esc(stage["highlight"])}</text>',
                f'  <rect x="{x + 14}" y="{card_y + 104}" width="{card_w - 28}" height="8" rx="4" fill="var(--track)"/>',
                f'  <rect x="{x + 14}" y="{card_y + 104}" width="{max(bar_w, 6)}" height="8" rx="4" fill="{color}"/>',
            ]
        )

        if is_current:
            cx = x + card_w // 2
            lines.extend(
                [
                    f'  <rect x="{cx - 98}" y="{card_y + card_h + 8}" width="196" height="22" rx="11" fill="var(--primary)"/>',
                    f'  <text x="{cx}" y="{card_y + card_h + 23}" text-anchor="middle" font-size="10.5" font-weight="700" fill="var(--on-primary)">▲ 工程齐备 · 转入 Track B 试点</text>',
                ]
            )

    lines.extend(
        [
            '  <text x="32" y="301" font-size="11.5" fill="var(--muted)">Stage 1–5 工程能力与 G40-01..G40-07 已入 CI；本轨仅反映工程代码交付，绝不折算为真实人工或商业签收。</text>',
            "",
            '  <line x1="32" y1="324" x2="1168" y2="324" stroke="var(--border)" stroke-width="1"/>',
            "",
            "  <!-- Track B: V4.0 Governance & 217-Node Sign-Off Ledger -->",
            f'  <text x="32" y="354" font-size="13.5" font-weight="700" fill="var(--fg)">{esc(track_b["title"])}</text>',
            f'  <text x="1168" y="354" text-anchor="end" font-size="12" font-weight="700" class="mono" fill="var(--warn)">{signed_nodes} / {total_nodes} 真实签收 · V3.2 (204) + V4.0 Delta (13)</text>',
            "",
            "  <!-- 217-Node Accounting Composition Bar -->",
            '  <rect x="32" y="368" width="1136" height="92" rx="12" fill="var(--card)" stroke="var(--warn)" stroke-opacity="0.55" stroke-width="1.2"/>',
            f'  <text x="48" y="392" font-size="12" fill="var(--fg)"><tspan font-weight="700">217 节点账本构成：</tspan>{esc(track_b["baseline_summary"])}</text>',
            f'  <text x="1152" y="392" text-anchor="end" font-size="12.5" font-weight="700" class="mono" fill="var(--warn)">真实签收 {signed_nodes} / {total_nodes} ({signed_pct:.1f}%)</text>',
        ]
    )

    # Proportional segmented bar across x=48..1152 (width = 1104)
    seg_x = 48
    seg_y = 406
    seg_total_w = 1104
    seg_h = 20
    remaining_w = seg_total_w
    short_labels = {
        "v32_workdeck": lambda s, tot: f"Workdeck V3.2 (W001..W158) · {s}/{tot} 已签收",
        "v32_trestle": lambda s, tot: f"Trestle {s}/{tot}",
        "v32_commercial": lambda s, tot: f"C14: {s}",
        "v40_delta": lambda s, tot: f"G40: {s}",
    }

    for idx, item in enumerate(composition):
        it_total = int(item["total"])
        it_signed = int(item["signed_off"])
        if idx == len(composition) - 1:
            sw = remaining_w
        else:
            sw = int(round(seg_total_w * (it_total / total_nodes)))
            remaining_w -= sw
        fill_w = int(round(sw * (it_signed / it_total))) if it_total > 0 else 0
        seg_label = short_labels.get(item["id"], lambda s, tot: f"{s}/{tot}")(it_signed, it_total)
        lines.append(
            f'  <rect x="{seg_x}" y="{seg_y}" width="{sw}" height="{seg_h}" rx="4" fill="var(--track)" stroke="var(--border)" stroke-width="1"/>'
        )
        if fill_w > 0:
            lines.append(
                f'  <rect x="{seg_x}" y="{seg_y}" width="{fill_w}" height="{seg_h}" rx="4" fill="var(--ok)"/>'
            )
        lines.append(
            f'  <text x="{seg_x + sw // 2}" y="{seg_y + 14}" text-anchor="middle" font-size="10.5" class="mono" fill="var(--muted)">{esc(seg_label)}</text>'
        )
        seg_x += sw

    lines.extend(
        [
            f'  <text x="48" y="446" font-size="11.5" fill="var(--muted)">{esc(track_b["axiom"])}</text>',
            "",
            "  <!-- Track B Three-Column Gate Matrix -->",
        ]
    )

    col_y = 476
    col_h = 312
    col_w = 368

    # Column 1: Engineering Gates Done
    c1_x = 32
    lines.extend(
        [
            f'  <rect x="{c1_x}" y="{col_y}" width="{col_w}" height="{col_h}" rx="12" fill="var(--card)" stroke="var(--border)" stroke-width="1"/>',
            f'  <text x="{c1_x + 14}" y="{col_y + 26}" font-size="13" font-weight="700" fill="var(--ok)">工程门控已就绪</text>',
            f'  <rect x="{c1_x + col_w - 114}" y="{col_y + 11}" width="100" height="22" rx="11" fill="var(--ok-bg)" stroke="var(--ok)" stroke-opacity="0.35"/>',
            f'  <text x="{c1_x + col_w - 64}" y="{col_y + 26}" text-anchor="middle" font-size="10.5" font-weight="600" fill="var(--ok)">不折算人工签收</text>',
        ]
    )
    for idx, item in enumerate(eng_gates):
        iy = col_y + 44 + idx * 66
        lines.extend(
            [
                f'  <rect x="{c1_x + 12}" y="{iy}" width="{col_w - 24}" height="58" rx="8" fill="var(--bg)" stroke="var(--border)" stroke-width="1"/>',
                f'  <circle cx="{c1_x + 28}" cy="{iy + 20}" r="7" fill="var(--ok-bg)" stroke="var(--ok)" stroke-width="1.2"/>',
                f'  <path d="M {c1_x + 24.5} {iy + 20} L {c1_x + 27.2} {iy + 22.8} L {c1_x + 31.8} {iy + 17.4}" fill="none" stroke="var(--ok)" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>',
                f'  <text x="{c1_x + 42}" y="{iy + 24}" font-size="11.5" font-weight="700" class="mono" fill="var(--ok)">{esc(item["code"])}</text>',
                f'  <text x="{c1_x + col_w - 22}" y="{iy + 24}" text-anchor="end" font-size="11.5" font-weight="700" fill="var(--fg)">{esc(item["title"])}</text>',
                f'  <text x="{c1_x + 22}" y="{iy + 45}" font-size="11" fill="var(--muted)">{esc(item["summary"])}</text>',
            ]
        )

    # Column 2: Current Blocking Real-World Gates (Pending Owner Sign-Off)
    c2_x = 416
    lines.extend(
        [
            f'  <rect x="{c2_x}" y="{col_y}" width="{col_w}" height="{col_h}" rx="12" fill="var(--warn-bg)" stroke="var(--warn)" stroke-width="2"/>',
            f'  <text x="{c2_x + 14}" y="{col_y + 26}" font-size="13" font-weight="700" fill="var(--warn)">当前阻塞真实门控</text>',
            f'  <rect x="{c2_x + col_w - 102}" y="{col_y + 11}" width="88" height="22" rx="11" fill="var(--bg)" stroke="var(--warn)" stroke-opacity="0.7"/>',
            f'  <text x="{c2_x + col_w - 58}" y="{col_y + 26}" text-anchor="middle" font-size="10.5" font-weight="700" class="mono" fill="var(--warn)">待签收 {blocking_done}/{blocking_total}</text>',
        ]
    )
    for idx, gate in enumerate(blocking_gates):
        iy = col_y + 44 + idx * 122
        svg_lines = gate.get("svg_lines", [])
        line1 = svg_lines[0] if len(svg_lines) > 0 else gate["summary"]
        line2 = svg_lines[1] if len(svg_lines) > 1 else ""
        lines.extend(
            [
                f'  <rect x="{c2_x + 12}" y="{iy}" width="{col_w - 24}" height="110" rx="10" fill="var(--bg)" stroke="var(--warn)" stroke-opacity="0.75" stroke-width="1.2"/>',
                f'  <circle cx="{c2_x + 26}" cy="{iy + 21}" r="4.5" fill="var(--warn)"/>',
                f'  <text x="{c2_x + 37}" y="{iy + 25}" font-size="11.5" font-weight="700" class="mono" fill="var(--warn)">{esc(gate["code"])}</text>',
                f'  <rect x="{c2_x + col_w - 98}" y="{iy + 11}" width="76" height="20" rx="10" fill="var(--warn-bg)"/>',
                f'  <text x="{c2_x + col_w - 60}" y="{iy + 24.5}" text-anchor="middle" font-size="10" font-weight="700" fill="var(--warn)">{esc(gate["badge"])}</text>',
                f'  <text x="{c2_x + 22}" y="{iy + 50}" font-size="12.5" font-weight="700" fill="var(--fg)">{esc(gate["title"])}</text>',
                f'  <text x="{c2_x + 22}" y="{iy + 72}" font-size="11" fill="var(--muted)">{esc(line1)}</text>',
                f'  <text x="{c2_x + 22}" y="{iy + 91}" font-size="11" fill="var(--muted)">{esc(line2)}</text>',
            ]
        )
    lines.append(
        f'  <text x="{c2_x + col_w // 2}" y="{col_y + col_h - 13}" text-anchor="middle" font-size="11" font-weight="700" fill="var(--warn)">▲ 仅当 H1 与 H2 全部真实签收后，才解锁右侧扩展</text>'
    )

    # Column 3: Locked Post-Pilot Extensions
    c3_x = 800
    lines.extend(
        [
            f'  <rect x="{c3_x}" y="{col_y}" width="{col_w}" height="{col_h}" rx="12" fill="var(--card)" stroke="var(--border)" stroke-width="1.2" stroke-dasharray="5 3"/>',
            f'  <text x="{c3_x + 14}" y="{col_y + 26}" font-size="13" font-weight="700" fill="var(--lock)">锁定后置扩展</text>',
            f'  <rect x="{c3_x + col_w - 114}" y="{col_y + 11}" width="100" height="22" rx="11" fill="var(--lock-bg)" stroke="var(--border)"/>',
            f'  <text x="{c3_x + col_w - 64}" y="{col_y + 26}" text-anchor="middle" font-size="10.5" font-weight="600" fill="var(--lock)">H1/H2 前锁定</text>',
        ]
    )
    for idx, ext in enumerate(locked_exts):
        iy = col_y + 44 + idx * 66
        lx = c3_x + 23
        ly = iy + 14
        lines.extend(
            [
                f'  <rect x="{c3_x + 12}" y="{iy}" width="{col_w - 24}" height="58" rx="8" fill="var(--bg)" stroke="var(--border)" stroke-width="1"/>',
                f'  <path d="M {lx + 2} {ly + 5} V {ly + 3} A 3 3 0 0 1 {lx + 8} {ly + 3} V {ly + 5}" fill="none" stroke="var(--lock)" stroke-width="1.3"/>',
                f'  <rect x="{lx}" y="{ly + 5}" width="10" height="7" rx="1.5" fill="none" stroke="var(--lock)" stroke-width="1.3"/>',
                f'  <text x="{c3_x + 39}" y="{iy + 24}" font-size="11" font-weight="700" class="mono" fill="var(--lock)">{esc(ext["code"])}</text>',
                f'  <text x="{c3_x + col_w - 22}" y="{iy + 24}" text-anchor="end" font-size="11.5" font-weight="700" fill="var(--fg)">{esc(ext["title"])}</text>',
                f'  <text x="{c3_x + 22}" y="{iy + 45}" font-size="11" fill="var(--muted)">{esc(ext["summary"])}</text>',
            ]
        )

    lines.extend(
        [
            "",
            f'  <text x="32" y="{height - 16}" font-size="11" fill="var(--muted)">Source: docs/roadmap.json · Charter: {esc(data["charter_doc"])} · Rendered by scripts/render_roadmap.py (CI verified)</text>',
            f'  <text x="1168" y="{height - 16}" text-anchor="end" font-size="11" class="mono" fill="var(--muted)">MIT OR Apache-2.0 · wkoa/workdeck</text>',
            "</svg>",
            "",
        ]
    )

    return "\n".join(lines)


def render_markdown(data: dict[str, Any]) -> str:
    validate_data(data)
    track_a: dict[str, Any] = data["track_a"]
    track_b: dict[str, Any] = data["track_b"]
    stages: list[dict[str, Any]] = track_a["stages"]
    composition: list[dict[str, Any]] = track_b["composition"]
    eng_gates: list[dict[str, Any]] = track_b["engineering_gates_done"]
    blocking_gates: list[dict[str, Any]] = track_b["blocking_real_gates"]
    locked_exts: list[dict[str, Any]] = track_b["locked_extensions"]

    signed_nodes = int(track_b["signed_off_nodes"])
    total_nodes = int(track_b["total_nodes"])

    lines: list[str] = [
        f'# {data["project"]} · Dual-Layer Visual Roadmap (V4.0)',
        "",
        f'> **{data["north_star"]}**  ',
        f'> - **Track A · 工程能力交付**：{track_a["headline"]}（工程基线 `{data["engineering_release"]}`，阶段 **{track_a["stages_completed"]}**，更新时间 `{data["updated_at"]}`）  ',
        f'> - **Track B · 217 节点真实人工与商业签收账本**：**`{signed_nodes} / {total_nodes}`**（{track_b["baseline_summary"]}；当前阻塞于 **`G40-H1 / W164 / C01`** 与 **`G40-H2 / W165 / C03`**）  ',
        f'> - **治理宪章依据**：[`{data["charter_doc"]}`](GOVERNANCE-CHARTER-V4.md)',
        "",
        "![Workdeck Dual-Layer Visual Roadmap](assets/roadmap.svg)",
        "",
        "---",
        "",
        "## 双轨演进与真实签收门控图（Mermaid）",
        "",
        "```mermaid",
        "flowchart LR",
        '    subgraph TrackA["Track A · 工程能力交付 (Engineering Delivery)"]',
    ]

    for stage in stages:
        node_id = stage["code"]
        label = f'{stage["code"]} {stage["short"]} ({stage["pct"]}% · {stage["badge"]})'
        lines.append(f'        {node_id}["{label}"]')
    chain = " --> ".join(s["code"] for s in stages)
    lines.append(f"        {chain}")
    lines.extend(
        [
            "    end",
            '    subgraph TrackB["Track B · V4.0 217 节点真实签收账本 (0 / 217)"]',
            '        H1["G40-H1 / W164 / C01 · 签收试点范围与基线 (待签收)"]',
            '        H2["G40-H2 / W165 / C03 · 跨 >=10 工作日 · 2 份真实交付 (待签收)"]',
            '        EXT["锁定后置扩展 · G40-R1 / G40-X1..X3 (锁定)"]',
            "        H1 --> H2 --> EXT",
            "    end",
            '    S5 -. "工程交付 ≠ 人工签收" .-> H1',
        ]
    )

    for stage in stages:
        if stage["status"] == "done":
            lines.append(
                f'    style {stage["code"]} fill:#dafbe1,stroke:#1a7f37,color:#1f2328'
            )
        elif stage["status"] == "current":
            lines.append(
                f'    style {stage["code"]} fill:#ddf4ff,stroke:#0969da,stroke-width:3px,color:#1f2328'
            )
    lines.extend(
        [
            "    style H1 fill:#fff8c5,stroke:#9a6700,stroke-width:2px,color:#1f2328",
            "    style H2 fill:#fff8c5,stroke:#9a6700,stroke-width:2px,color:#1f2328",
            "    style EXT fill:#eff2f5,stroke:#57606a,stroke-dasharray: 5 3,color:#57606a",
            "```",
            "",
            "---",
            "",
            "## Track A · 工程能力交付明细（Stage 1 → Stage 5）",
            "",
            "| 阶段 | 工程状态 | 代码进度 | 已在代码与 CI 中落地 | 剩余事项 / 转入 Track B 说明 |",
            "| --- | --- | :---: | --- | --- |",
        ]
    )

    for stage in stages:
        done_str = "<br>".join(f"• {item}" for item in stage["done"])
        rem_str = (
            "<br>".join(f"• {item}" for item in stage["remaining"])
            if stage["remaining"]
            else "—（工程阶段已交付）"
        )
        lines.append(
            f'| **{stage["code"]} · {stage["short"]}** | {stage["badge"]} | `{stage["pct"]}%` | {done_str} | {rem_str} |'
        )

    lines.extend(
        [
            "",
            "---",
            "",
            f"## Track B · V4.0 治理与 217 节点真实签收账本（`{signed_nodes} / {total_nodes}`）",
            "",
            f"> **{track_b['axiom']}**",
            "",
            "### 1. 217 节点账本构成（`V3.2 204 + V4.0 Delta 13`）",
            "",
            "| 账本分区 | 节点范围 | 总节点数 | 当前真实签收 | 状态说明 |",
            "| --- | --- | :---: | :---: | --- |",
        ]
    )

    for item in composition:
        lines.append(
            f'| **{item["label"]}** | `{item["code"]}` | `{item["total"]}` | `{item["signed_off"]} / {item["total"]}` | {item["engineering_note"]} |'
        )
    lines.append(
        f"| **合计（217 节点）** | `W158 + T32 + C14 + G40(13)` | **`{total_nodes}`** | **`{signed_nodes} / {total_nodes}`** | **严禁以自动化测试或代码落地替代真实人工与商业签收** |"
    )

    lines.extend(
        [
            "",
            "### 2. 工程门控已就绪（Engineering Gates Done — 不折算人工签收）",
            "",
        ]
    )
    for item in eng_gates:
        lines.append(f'- [x] **`{item["code"]}` · {item["title"]}** — {item["summary"]}')

    lines.extend(
        [
            "",
            "### 3. 当前阻塞真实门控（Current Blocking Real-World Gates · Pending Owner Sign-Off）",
            "",
        ]
    )
    for gate in blocking_gates:
        mark = "x" if gate.get("done") else " "
        lines.append(
            f'- [{mark}] **`{gate["code"]}` · {gate["title"]}**（{gate["badge"]}）— {gate["summary"]}'
        )

    lines.extend(
        [
            "",
            "### 4. 锁定后置扩展（Locked Post-Pilot Extensions · 仅在 `G40-H1` 与 `G40-H2` 签收后解锁）",
            "",
        ]
    )
    for ext in locked_exts:
        lines.append(
            f'- [ ] **`{ext["code"]}` · {ext["title"]}**（锁定于 `{ext["locked_by"]}`）— {ext["summary"]}'
        )

    lines.extend(
        [
            "",
            "---",
            "",
            "## 如何保持 Dual-Layer Roadmap 与宪章同步",
            "",
            "本页面与 `docs/assets/roadmap.svg` 均由 [`docs/roadmap.json`](roadmap.json) 自动生成，并由 GitHub Actions CI 通过 `--check` 强制校验同步（遵循 [`docs/GOVERNANCE-CHARTER-V4.md`](GOVERNANCE-CHARTER-V4.md) 与 `AGENTS.md` Article V）：",
            "",
            "```bash",
            "# 每次完成工程里程碑或真实签收后编辑 docs/roadmap.json，然后运行：",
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
