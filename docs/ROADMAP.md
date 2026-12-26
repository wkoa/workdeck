# Workdeck × Trestle · Dual-Layer Visual Roadmap (V4.0)

> **双轨诚实口径：Track A 工程能力交付与 Track B 217 节点真实人工/商业签收严格分离，绝不以自动化测试或工程交付折算真实签收。**  
> - **Track A · 工程能力交付**：Stage 1–5 工程能力与 V4.0 治理门控（G40-01..G40-07）已交付，转入 Track B 真实人工试点签收（工程基线 `v1.0.0`，阶段 **5 / 5**，更新时间 `2026-12-25`）  
> - **Track B · 217 节点真实人工与商业签收账本**：**`0 / 217`**（原 V3.2 204 节点（Workdeck 158 + Trestle 32 + 商业验证 14 [C01..C14]） + V4.0 13 治理增量（G40-01..G40-X3）；当前阻塞于 **`G40-H1 / W164 / C01`** 与 **`G40-H2 / W165 / C03`**）  
> - **治理宪章依据**：[`docs/GOVERNANCE-CHARTER-V4.md`](GOVERNANCE-CHARTER-V4.md)

![Workdeck Dual-Layer Visual Roadmap](assets/roadmap.svg)

---

## 双轨演进与真实签收门控图（Mermaid）

```mermaid
flowchart LR
    subgraph TrackA["Track A · 工程能力交付 (Engineering Delivery)"]
        S1["S1 底座与团队办公 (100% · 工程已交付)"]
        S2["S2 个人台与受控RSI (100% · 工程已交付)"]
        S3["S3 随手记与OPC回合 (100% · 工程已交付)"]
        S4["S4 治理与防回滚锚点 (100% · 工程已交付)"]
        S5["S5 流式Agent与设置台 (100% · 工程就绪)"]
        S1 --> S2 --> S3 --> S4 --> S5
    end
    subgraph TrackB["Track B · V4.0 217 节点真实签收账本 (0 / 217)"]
        H1["G40-H1 / W164 / C01 · 签收试点范围与基线 (待签收)"]
        H2["G40-H2 / W165 / C03 · 跨 >=10 工作日 · 2 份真实交付 (待签收)"]
        EXT["锁定后置扩展 · G40-R1 / G40-X1..X3 (锁定)"]
        H1 --> H2 --> EXT
    end
    S5 -. "工程交付 ≠ 人工签收" .-> H1
    style S1 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S2 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S3 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S4 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S5 fill:#ddf4ff,stroke:#0969da,stroke-width:3px,color:#1f2328
    style H1 fill:#fff8c5,stroke:#9a6700,stroke-width:2px,color:#1f2328
    style H2 fill:#fff8c5,stroke:#9a6700,stroke-width:2px,color:#1f2328
    style EXT fill:#eff2f5,stroke:#57606a,stroke-dasharray: 5 3,color:#57606a
```

---

## Track A · 工程能力交付明细（Stage 1 → Stage 5）

| 阶段 | 工程状态 | 代码进度 | 已在代码与 CI 中落地 | 剩余事项 / 转入 Track B 说明 |
| --- | --- | :---: | --- | --- |
| **S1 · 底座与团队办公** | 工程已交付 | `100%` | • Trestle 1.0.0（27 crates：Cordon L0–L3、Waybook、Weir、Telepane、Workgraph、Ferry、Tallier）<br>• Workdeck 11 模块团队办公（IM/邮件/云盘/文档/看板/OA/WebRTC/域名与邮件 Agent 运维）<br>• Server + Desktop Tauri 2 + Android 会议平板 APK 三端 Release 流水线与全绿 CI | —（工程阶段已交付） |
| **S2 · 个人台与受控RSI** | 工程已交付 | `100%` | • 私有「今天」与「我的看板」（与团队搜索/MCP 严格隔离，Cache-Control: private, no-store）<br>• 独立留样对照回放、退回修改、L2 确认启用与历史版本回滚<br>• Tallier 硬件 BOM / 备料与成本试算 | —（工程阶段已交付） |
| **S3 · 随手记与OPC回合** | 工程已交付 | `100%` | • 私有随手记、分类复盘学习与 L2 Forget 遗忘清除<br>• 本机 oMLX 动态 /v1/models 探测、多模型切换与 settings.json 内存擦除读取<br>• OPC 经营回合规划、结转、复盘与 Cmd/Ctrl+Shift+N 全局快捷直达 | —（工程阶段已交付） |
| **S4 · 治理与防回滚锚点** | 工程已交付 | `100%` | • 物理隔离 --authority-dir（Ed25519 签名头 + SHA-256 哈希链），实测拦截快照回滚<br>• G0 价值 → G5 行动 6 级目标链声明、单调收敛校验与撤回级联阻断（不自动签发执行权）<br>• 独立期望清单冻结、显式 RFC 3339 时间观察、可比回合与来源撤回影响预览 | —（工程阶段已交付） |
| **S5 · 流式Agent与设置台** | 工程就绪 | `100%` | • 多轮流式 Agent 线程运行时（SSE 实时流式输出 turn_start..turn_end、10 个 owner 级 Cordon L0ReadOnly 工具含 workspace.list_channels / list_calendar / list_approvals / personal.pilot_status、7 种可审核动作 [1 L1 提醒 + 6 L2 受治理变更含 create_calendar_event / post_channel_message]、内联 L1/L2 审批挂起与 --authority-dir 防回滚重验、SHA-256 哈希链 ThreadReceiptBundle 回执包及零副作用确定性只读回放）<br>• 全栈协同与桌面日常化升级：统一通知中心（GET /api/notifications 与顶栏 🔔 铃铛，严守频道成员隔离且不隐式已读/放行）、升级版 ⌘K 命令面板、文档 .md 导出（GET /api/docs/{id}/export）与安全 Markdown 预览、云盘目录重命名（PATCH /api/drive/folders/{id}）与白名单内联预览、日历批量导出（GET /api/calendar/export.ics）、Desktop Tauri 系统托盘直达（#today / #settings / launcher_prefs.json）及 macOS 打包脚本（scripts/build_desktop_macos.sh）<br>• OPC 金额防百倍误读修复（personal.opc_overview 输出主单位 *_formatted 字符串与 minor_unit_divisor: 100）、零 innerHTML 安全流式 Markdown UI（web/agent_thread.js）、跨模块深链接（邮件/文档/任务/日程/OPC 直达 #today 流式线程）及线程生命周期控制（PATCH/DELETE 重命名/完成/中止/删除与 409 未决审批/并发锁守卫）<br>• V4.0 自用试点工程证据包导出（GET /api/personal/pilot/evidence-pack 与 ?download=1 及前端 Pilot Pack 弹窗，明确声明 human_signoff_status = unverified_engineering_evidence_pack_not_track_b_signoff，严格保持 Track B 0 / 217 不变）<br>• 独立 #settings 前端设置中心（web/settings.js）、流式线程界面（web/agent_thread.js）与首次启动引导向导（First-Launch Onboarding Wizard）<br>• 本地 oMLX 默认跟随服务推理参数（按需覆写）+ 多厂商 OpenAI 兼容 API Key 与公司默认配置（Company Defaults），精简 #today 顶栏并自动挂载物理隔离 authority-anchor<br>• 跨模型审计驱动的 P1 安全加固：连接时 DNS IP 钉扎（防 DNS 重绑定 SSRF）、同源绑定 API Key 自动清除、非破坏性局部设置补丁更新、以及便携备份导出密钥脱敏（redacted_for_backup）<br>• 全面对齐 V4.0 宪章诚实口径：本地/未计费推理 ≠ 零总成本（未计量项为 unknown）；内部 SHA-256 自记账本 ≠ 外部实收（C04/C12）；线程运行回执与 PilotEvidencePack ≠ Track B 人工签收 | • 工程能力已齐备；所有真实人工与商业签收严格转入 Track B 217 节点账本独立核算（当前 0 / 217，阻塞于 G40-H1 / G40-H2） |

---

## Track B · V4.0 治理与 217 节点真实签收账本（`0 / 217`）

> **宪章铁律（三问治理）：工程落地与自动化测试通过 ≠ 真实人工签收 ≠ 外部实收商业验证；本地免费推理 ≠ 零总成本（未计量成本为 unknown）。**

### 1. 217 节点账本构成（`V3.2 204 + V4.0 Delta 13`）

| 账本分区 | 节点范围 | 总节点数 | 当前真实签收 | 状态说明 |
| --- | --- | :---: | :---: | --- |
| **Workdeck V3.2 基线** | `W001..W158` | `158` | `0 / 158` | 工程基线已入 v1.0.0，待真实周期签收 |
| **Trestle 底层协议** | `T01..T32` | `32` | `0 / 32` | T01..T31 已交付；T32 真实计量锁定于 G40-X1 |
| **商业验证门控** | `C01..C14` | `14` | `0 / 14` | 需真实自营交付、客户反馈与外部实收凭证（含 C04 / C12） |
| **V4.0 治理增量** | `G40-01..G40-X3` | `13` | `0 / 13` | 7 工程增量已落地 + 2 阻塞人工试点 + 4 锁定后置扩展 |
| **合计（217 节点）** | `W158 + T32 + C14 + G40(13)` | **`217`** | **`0 / 217`** | **严禁以自动化测试或代码落地替代真实人工与商业签收** |

### 2. 工程门控已就绪（Engineering Gates Done — 不折算人工签收）

- [x] **`G40-01..G40-07` · V4.0 三问治理与口径对齐** — G0–G5 目标链、冻结期望与未知成本诚实口径
- [x] **`--authority-dir` · 独立防回滚权威锚点** — Ed25519 + SHA-256 物理隔离日志与快照拦截
- [x] **`Agent Thread` · 多轮流式 Agent 与证据包** — SSE + 10 L0 / 7 动作 / Markdown / 证据包回执
- [x] **`#settings & P1` · 设置中心与 P1 安全加固** — DNS 钉扎 / 同源清密钥 / 局部补丁 / 备份脱敏

### 3. 当前阻塞真实门控（Current Blocking Real-World Gates · Pending Owner Sign-Off）

- [ ] **`G40-H1 / W164 / C01` · 签收试点范围与基线期望**（待本人签收）— 由产品负责人书面确认个人/OPC 真实试点范围、冻结期望基线与成本/账本诚实口径，不以合成演示数据替代。
- [ ] **`G40-H2 / W165 / C03` · 跨 ≥10 工作日 · 2 份真实自营交付**（待本人签收）— 跨至少 10 个工作日完成 2 份不同真实自营交付与复盘签收，实测验证遗漏检出、自报分钟与防回滚可用性。

### 4. 锁定后置扩展（Locked Post-Pilot Extensions · 仅在 `G40-H1` 与 `G40-H2` 签收后解锁）

- [ ] **`G40-R1 / W166` · 受约束 RSI 启用**（锁定于 `G40-H1 + G40-H2`）— 禁改目标主体、权限范围、预算与验收标准
- [ ] **`G40-X1 / T32 / W167 / C06` · 真实资源与成本计量**（锁定于 `G40-H1 + G40-H2`）— 真实能耗/硬件/货币计量（替代 unknown）
- [ ] **`G40-X2 / W169 / C10` · 多人真实交接与复核**（锁定于 `G40-H1 + G40-H2`）— 多人真实交接与跨自然人独立复核签收
- [ ] **`G40-X3 / W170 / C12` · 权威外部实收对账**（锁定于 `G40-H1 + G40-H2`）— 权威外部实收对账（区分内部自记账本）

---

## 如何保持 Dual-Layer Roadmap 与宪章同步

本页面与 `docs/assets/roadmap.svg` 均由 [`docs/roadmap.json`](roadmap.json) 自动生成，并由 GitHub Actions CI 通过 `--check` 强制校验同步（遵循 [`docs/GOVERNANCE-CHARTER-V4.md`](GOVERNANCE-CHARTER-V4.md) 与 `AGENTS.md` Article V）：

```bash
# 每次完成工程里程碑或真实签收后编辑 docs/roadmap.json，然后运行：
python3 scripts/render_roadmap.py

# CI 校验（若未重新渲染则报错）：
python3 scripts/render_roadmap.py --check
```
