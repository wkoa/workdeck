# Workdeck × Trestle V4.0 治理宪章（Three-Questions Governance Charter）

> **适用范围**：本宪章是 `wkoa/workdeck` 与 `wkoa/trestle` 在个人助理、一人公司（OPC）自营及团队协同场景下的公开、可复用治理基准（Dual-Licensed under `MIT OR Apache-2.0`）。  
> **核心铁律**：**工程交付与自动化测试通过 ≠ 真实人工签收 ≠ 经外部实收验证的商业成果。**

---

## 0. 为什么需要 V4.0 三问治理宪章

AI Agent 在办公与自营场景中真正危险的不是「模型偶尔答错」，而是三类系统性失真：

1. **目标漂移与越权代签**：系统从历史聊天、项目或模型猜测中「自动补写使命与战略」，或把目标评审当成执行放行凭证。
2. **遗漏不可见与假装通过**：只汇报被挑选出的成功条目、把未验证字段填成 `0` 或「已通过」，掩盖未完成义务与结构冲突。
3. **成本错觉与账本冒充实收**：把「本机免费推理」误算为零总成本，或把内部自记账本误当成经第三方核实的外界收款与商业验证。

Workdeck × Trestle V4.0 治理内核围绕**三个第一性原理问题**建立不可绕过的工程与制度边界：

| 第一性原理问题 | 治理域 | 核心底线 |
| --- | --- | --- |
| **1. 目标谁定义？** | Goal Governance | `G0–G5` 归属清晰、单调收敛、物理隔离防回滚锚点；绝不把 `G` 级别混同 `Cordon L0–L3` 风险级 |
| **2. 错了谁发现？** | Independent Verification | 执行前冻结独立期望清单；确定性遗漏/失配核查；逐产物独立人工签收；未知显式保留为 `unknown` |
| **3. 代价谁承担？** | Accountability & Cost Honesty | 硬执行上限；计划与自报人工分钟分离（`0 ≠ unset`）；本地推理总成本为 `unknown`；自记账本 ≠ 外部实收；RSI 不可改写治理边界 |

---

## 第一问：目标谁定义？（Goal Governance）

### 1.1 `G0–G5` 六级目标归属与单调收敛

| 目标层级 | 中文含义 | 定义与确认责任主体 | 约束规则 |
| --- | --- | --- | --- |
| **`G0`** | 价值（Values） | 仅限人类责任人（`Project Owner` / 产品负责人） | 绝不从旧笔记、历史回合、项目列表或模型推理中自动生成 |
| **`G1`** | 使命（Mission） | 仅限人类责任人（`Project Owner` / 产品负责人） | 新工作区保持空白，必须由经认证的责任人主动登记并经独立 `L2` 确认 |
| **`G2`** | 战略（Strategy） | 提案可起草，但必须由责任人经独立 `L2` 明确确认 | 必须精确绑定已确认的父级版本 `{id, version}`，不可扩大父级数据范围与受益人 |
| **`G3`** | 阶段（Stage） | 提案可起草，但必须由责任人经独立 `L2` 明确确认 | 必须单调收敛父级效果集合、启动硬上限与计划分钟上限，且保留各自验收标准 |
| **`G4`** | 任务（Task） | 受约束任务边界，挂接已确认的 `G3` 精确版本 | 仅限定本任务的明确范围与验收条件，不可借用旧版本确认延续生效 |
| **`G5`** | 行动（Action） | 具体有界动作，挂接已确认的 `G4` 精确版本 | 必须受单次预算上限与显式风险审批约束；父级撤回或更新后立即失效（fail-closed） |

- **版本不可篡改与级联失效**：更新任何层级都保留旧版本与历史确认记录；一旦父级出现新版本、撤回或未确认状态，所有下级立即失去有效链状态，不得把历史日期或旧签收补算为新版本许可。
- **不冒充第二人审核**：单人工作区下的 `L2` 确认仅证明「当前经认证的本人会话记录了确认动作」，不宣称存在独立的第二自然人审批。

### 1.2 物理隔离的防回滚权威锚点（`--authority-dir`）

- 工作区快照（`--data-dir`）不能自证自己是最新状态。若还原旧备份，快照内历史确认记录可能「复活」已被撤回的目标或来源。
- V4.0 引入物理分离的 **`--authority-dir`**（环境变量 `WORKDECK_AUTHORITY_DIR`）：
  - 以独立 Ed25519 签名头 + SHA-256 哈希链持久化权威水位与撤回日志（Unix `0700`/`0600` 权限；若与 `--data-dir` 重叠、互嵌或通过符号链接指向同一路径，服务端启动即 fail-closed 拒绝）。
  - 每次执行 `POST /api/personal/goal-review` 或 `POST /api/personal/source-impact` 都会从磁盘重新验签与核对水位：一致时返回 `detached_authority_verified`；检测到快照滞后或回滚时 fail-closed 返回 `rollback_detected`（`can_resolve = false`、`report = currentness_unknown`）。
  - **未配置 `--authority-dir` 时诚实降级**：返回 `trust_state = "independent_head_unavailable"` 与 `currentness_unknown`，绝不以工作区快照自证当前性。
  - **运维铁律**：日常备份与还原 `--data-dir` 时，严禁同时覆盖或回退 `--authority-dir`。

### 1.3 严格区分 `G0–G5` 目标层级与 `Cordon L0–L3` 风险层级

`G0–G5` 与 `Cordon L0–L3` 属于两条正交轴，**任何代码、文档、UI 或 Agent 提示词均不得混淆二者**：

- **`G0–G5`（Goal Hierarchy）**回答「**为什么做、为谁做、按什么标准算通过**」。
- **`Cordon L0–L3`（Execution Risk Tier）**回答「**这一步操作本身有多危险、需要何种放行机制**」：
  - `L0ReadOnly`：只读查询、核查与预览；
  - `L1ReversibleDraft`：可逆草稿或局部可撤回写入；
  - `L2HumanConsent`：需单次 Ed25519 签名确认的敏感或治理变更；
  - `L3Forbidden`：永久硬拒绝，绝不暴露给 Copilot 或 MCP `tools/list`。
- **关键约束**：通过 `G0–G5` 目标链核查（即使在 `detached_authority_verified` 状态下）**永远不会自动签发执行授权**（`POST /api/personal/goal-review` 恒定返回 `read_only = true` 与 `execution_authorization_issued = false`）。

---

## 第二问：错了谁发现？（Independent Verification）

### 2.1 执行前冻结独立期望清单

- 在受治理的独立期望清单回合（`round/open_accounted`）启动前，服务端直接从当前工作区状态读取所有已登记、未完成且未取消的工作项形成**独立基线清单**，并在批准瞬间与目标、范围、硬上限、截止口径一同冻结。
- 客户端不可通过仅挑选 1–5 项子集来缩小基线清单；未纳入本轮契约的基线项目必须明确标记为「未选 / 遗漏可见」，而不能被静默隐藏。
- 批准后新增于项目的登记项在截止前单列为「基线外登记」，不得改写已冻结清单；结算后新增记录亦不得回写历史报告。

### 2.2 确定性失配与遗漏核查

- 每项交付必须对照冻结来源运行确定性结构检查：缺失产物、缺行、重复行、额外未声明行、文本或分类不符一律不通过结构核对。
- 当原始材料本身存在冲突或缺少依据时，草稿必须将该项标为「待核」，不得静默丢弃。
- **核心区分**：`结构核对与来源一致` ≠ `来源所述现实事实已被证实`。

### 2.3 逐产物独立人工签收

- **规则/模型执行**、**确定性结构检查**与**人类逐产物签收（`L2` `round/verify`）**是三件严格分离的事。
- 签收绑定具体运行与产物版本；退回草稿只否决该产物，不自动修改规则，也不把普通路径签收冒充为受治理回合签收。
- 在按显式 RFC 3339 时间点观察（`POST /api/personal/dated-preview`）时，仅基于明确提供的 `as_of` 与已记录事件静态评估，不读取本机时钟猜测用户意图，也不虚构外部履约时间。

### 2.4 未知与缺失必须显式保留（严禁伪造零值）

- 任何未测量、未填写、未验证或无外部证据支撑的字段，必须显式保持为 `unknown` / `null` / `unverified` / `missing`：
  - 未配置独立权威锚点 → `currentness_unknown`（而非「最新」）；
  - 无已登记交付证据 → `missing_evidence`（而非「现实未发生」或「已通过」）；
  - 未填写本人实际耗时 → `unset / unknown`（而非 `0` 分钟）；
  - 未计量电量、硬件折旧与外部成本 → `unknown`（而非 `0` 元）。

---

## 第三问：代价谁承担？（Accountability & Cost Honesty）

### 3.1 硬执行上限与责任锁定

- 每个受治理回合在开轮时由责任人显式确认启动次数硬上限（`attempts` / `max_starts`），每次成功登记的启动确定性扣减一次（幂等重试不重复扣减）；达上限、源撤回或权威锚点发现回滚即 fail-closed 停止。
- 任务一旦纳入受治理轨道，后续执行不可通过未受治理的旧路径绕开责任记录。

### 3.2 计划人工分钟与自报实际分钟分离（`0 ≠ unset`）

- **计划人工分钟（`planned_minutes`）** 是开轮前的预期投入参考，不是强制中断执行的硬时钟。
- **本人自报实际分钟（`actual_minutes`）** 是选填、主观自报记录，与计划值独立保存：
  - 未填写保持 `unset / unknown`，不可默认回填为 `0`；
  - 即使显式填写 `0`，也绝不等价于「零成本」或「无隐性人力/机会成本」。

### 3.3 严禁从「本机 / 免费推理」推断总成本为零

- Workdeck 支持通过本机回环 `oMLX`（`127.0.0.1`）及多厂商 OpenAI 兼容端点提供辅助能力。
- **成本诚实铁律**：即便本机 `oMLX` 推理不存在第三方 API 按 Token 计费，**本机电费、硬件折旧与磨损、维护排障耗时、人工复核成本及其他未计量支出均保持 `unknown`**。
- 任何统计面板、汇报摘要或文档都不得将「本机推理 API 费用为 0」表述为「总成本为 0」或据此推导未经证实的 ROI / 因果节省。

### 3.4 严禁混淆内部自记账本与权威外部实收（`C04` / `C12`）

- OPC 现金流模块（`/api/personal/opc/cashflow`、`/api/personal/opc/summary`）采用 SHA-256 哈希链确保**本地自记记录的防篡改完整性**。
- 然而，**内部自记账本条目（Self-Recorded Internal Ledger）绝不等同于经银行流水、支付机构回执、发票系统或客户对账确认的权威外部实收（Verified External Revenue Receipts，对应商业门控 `C04` / `C12`）**。
- UI、API 文档与路线图必须始终将二者明确区分，禁止用内部自记账本总额直接宣称商业验证已达标。

### 3.5 受约束 RSI 的不可逾越红线

- 递归自我改进（RSI / 个人分类规则与流程改进）在工程上仅允许基于独立留样数据集进行离线只读回放与候选展示，并受以下不可变红线约束：
  1. **绝不修改目标责任主体（Goal Owners）**；
  2. **绝不扩张权限边界与数据访问范围（Authority Scopes）**；
  3. **绝不突破或改写预算与启动次数上限（Budgets & Ceilings）**；
  4. **绝不篡改验收标准、独立留样或评估量表（Acceptance Criteria & Holdouts）**；
  5. **绝不绕过人类 `L2` 显式确认自动上线**。
- 生产级受约束 RSI 的正式启用由门控 **`G40-R1 / W166`** 锁定，必须先完成真实试点门控 `G40-H1` 与 `G40-H2`。

### 3.6 多轮流式 Agent 线程运行时与纵深安全防线（Agent Thread Runtime & P1 Security Hardening）

面向日常个人与 OPC 执行的多轮流式 Agent 线程运行时（`/api/personal/agent/threads*`、`web/agent_thread.js`）将三问治理直接下沉为运行时硬约束：

- **目标锚定与防回滚重验（第一问）**：线程可选绑定已确认的 `G0–G5` 目标键；每轮流式执行及每次挂起 `L1/L2` 动作放行前（`POST /api/personal/agent/threads/{id}/actions/{action_id}/decision`），服务端都会重新校验目标状态与 `--authority-dir` 物理隔离防回滚锚点，若目标已撤回或检测到快照回滚则 fail-closed 中止。
- **可观测流式迭代、内联审批挂起与确定性回放（第二问）**：单轮执行通过 `text/event-stream`（SSE）实时输出 `turn_start`、`goal_check`、`tool_call`、`tool_result`、`delta`、`consent_required`、`turn_end`、`error` 事件；仅开放 **10 个** owner 级 `Cordon L0ReadOnly` 只读工具（`personal.search_notes`、`personal.list_tasks`、`personal.opc_overview`、`personal.list_reminders`、`personal.pilot_status`、`workspace.search_mail`、`workspace.search_docs`、`workspace.list_calendar`、`workspace.list_approvals`、`workspace.list_channels`，其中 `workspace.list_channels` 严格过滤仅限公开频道或责任人已加入的频道/私信，绝不泄露未加入的私密频道），且 `personal.opc_overview` 同步输出主单位格式化金额字段（`*_formatted` 与 `minor_unit_divisor: 100`）防止模型 100 倍金额误读；全部 **7 种可审核提议动作（1 个 `L1` 个人提醒 `create_reminder` + 6 个 `L2` 受治理变更 `save_doc`、`create_mail_draft`、`create_kanban_task`、`record_opc_cashflow`、`create_calendar_event`、`post_channel_message`）** 均挂起为内联审批卡片（`awaiting_consent`）等待明确决策，绝不自动执行（`post_channel_message` 额外强制校验目标频道成员权限）；线程生命周期管理（`PATCH` / `DELETE /api/personal/agent/threads/{id}`）在存在未决审批或并发执行时返回 `409 Conflict` 拒绝变更或删除；所有事件按 SHA-256 哈希链持久化，可导出自包含 `ThreadReceiptBundle` 回执包并支持零副作用确定性只读回放（`POST /api/personal/agent/threads/{id}/replay`）。
- **硬预算上限与诚实边界（第三问）**：线程强制受 `max_turns`（`1..=100`）与 `max_tool_calls`（`1..=120`）硬上限约束；本地/未计费推理总成本始终标记为 `unknown`，内部自记账本与外部实收严格区分，且线程运行回执明确声明绝不折算为 Track B 217 节点人工/商业签收。
- **统一通知中心与桌面托盘治理（Unified Notifications & Desktop Tray Governance）**：`GET /api/notifications` 严格按当前已认证责任人与频道成员身份聚合审批、提醒、Agent 挂起审批、未读邮件与提及计数，绝不越权泄露私密频道或他人个人条目，且拉取通知绝不隐式标为已读或自动批准；桌面端系统托盘（`desktop-tauri`）仅管理受控本地子进程及无密钥 `launcher_prefs.json` 偏好，状态徽标只反映实时探测结果，不替代或绕过任何治理门控。
- **工程级试点证据包导出（`PilotEvidencePack`，`GET /api/personal/pilot/evidence-pack`）**：支持导出无密钥、带确定性 `pack_digest` 的 JSON 证据包（可选 `?download=1` 下载），聚合责任人的 `G0–G5` 目标链、受治理回合摘要、全部线程及 SHA-256 链校验状态与 `--authority-dir` 防回滚锚点元数据，仅用于辅助真实责任人（`Project Owner`）准备 `G40-H1 / G40-H2` 人工评审。该导出明确声明 **`human_signoff_status = "unverified_engineering_evidence_pack_not_track_b_signoff"`**，并将 Track B 真实签收账本严格保持在 **`0 / 217`**（`track_b_signoff_count = 0`、`track_b_total_nodes = 217`），绝不自动推进任何人工或商业签收节点。
- **跨模型审计驱动的 P1 纵深安全加固**：
  1. **连接时 DNS IP 钉扎（Connect-Time DNS IP Pinning）**：远端模型探测与外部 Provider 请求在校验解析 IP 非回环/私网/链路本地地址后，于连接建立阶段直接钉扎已验证 IP，阻断 DNS 重绑定 SSRF；
  2. **同源绑定 API Key 自动清除（Origin-Bound Key Clearing）**：服务端持久化 API Key 严格绑定于 `(provider_mode, scheme, host, port)`，切换模式或端点源且未显式提供新密钥时自动清除旧密钥，防止凭证被劫持外泄；
  3. **非破坏性局部设置补丁（Non-Destructive Partial Settings Patches）**：个人与组织设置更新保留未提交字段及同源已存密钥，避免误清空无关配置；
  4. **便携备份导出密钥脱敏（Backup Export Secret Redaction）**：`GET /api/admin/backup` 通过 `redacted_for_backup()` 自动清除 `omlx.api_key`、`org_defaults.default_model.api_key`、`llm_config.api_key`、`oidc_config.client_secret`、Webhook 签名密钥及基础设施令牌/口令。

---

## 四、217 节点真实签收核算账本（217-Node Sign-Off Accounting Ledger）

为了杜绝「把代码写完当成真实验收完成」，Workdeck × Trestle V4.0 采用**双轨独立核算**：

- **Track A · 工程能力交付（Engineering Delivery）**：衡量代码实现、契约测试、安全防火墙与 CI 绿灯（阶段 `S1–S5` + `G40-01..G40-07`）。
- **Track B · 217 节点真实人工与商业签收账本（Human & Commercial Sign-Off Ledger）**：衡量真实责任人在真实业务周期中的书面签收与外部实收证据。

> **唯一合法核算公式**：
> `217 总节点 = 原 V3.2 基线 204 节点（Workdeck 158 + Trestle 32 + 商业验证 14 [C01..C14]） + V4.0 治理增量 13 节点（G40-01..G40-07 + G40-H1/H2 + G40-R1/X1..X3）`

### 4.1 总体构成与当前真实签收状态

| 账本分区 | 节点编号范围 | 节点数 | 工程实现状态 | 真实人工/商业签收 | 说明 |
| --- | --- | :---: | --- | :---: | --- |
| 原 V3.2 · Workdeck 节点 | `W001..W158` | 158 | 代码与测试已交付 | `0 / 158` | 工程基线已入 `v1.0.0`，待真实业务周期签收 |
| 原 V3.2 · Trestle 底座节点 | `T01..T32` | 32 | `T01..T31` 已交付；`T32` 真实计量后置 | `0 / 32` | 底层协议与纯核验证通过，不替代人工签收 |
| 原 V3.2 · 商业验证节点 | `C01..C14` | 14 | 仅支持本地辅助记录，未接入外部实收核验 | `0 / 14` | 需真实自营交付、客户反馈与外部实收凭证（含 `C04`/`C12`） |
| V4.0 · 治理工程增量 | `G40-01..G40-07` | 7 | 7 / 7 工程能力已落地 | `0 / 7` | 代码与 CI 已就绪，仍须随真实试点一并签收 |
| V4.0 · 阻塞型人工试点门控 | `G40-H1`, `G40-H2` | 2 | 试点基础设施已就绪 | **`0 / 2`（当前阻塞）** | 必须由产品负责人基于真实业务签收 |
| V4.0 · 锁定后置扩展门控 | `G40-R1`, `G40-X1..X3` | 4 | 按宪章保持锁定 | `0 / 4`（锁定） | 仅在 `G40-H1` 与 `G40-H2` 签收后方可解锁推进 |
| **合计（Total Ledger）** | **217 节点** | **217** | **Track A 工程就绪** | **`0 / 217`** | **绝不将测试/交付进度折算为人工或商业签收百分比** |

### 4.2 V4.0 13 个治理增量节点清单

#### A. V4.0 工程门控（`G40-01..G40-07` — 工程已就绪，不替代人工签收）

| 节点 | 对应三问 | 工程交付范围 | 为什么不能等同于真实签收 |
| --- | --- | --- | --- |
| `G40-01` | 目标谁定义 | 完整 `G0–G5` 目标声明链、单调父级收敛校验与 `execution_authorization_issued = false` 只读评审 | 需在真实自营目标演进中验证粒度与撤回体验 |
| `G40-02` | 目标谁定义 | 物理隔离 `--authority-dir`（Ed25519 签名头 + SHA-256 链）与快照回滚拦截（`rollback_detected`） | 需在真实长期运行与备份恢复演练中确认运维闭环 |
| `G40-03` | 错了谁发现 | 独立期望清单冻结（`round/open_accounted`）、基线外登记单列与确定性失配/遗漏核查 | 需在真实交付回合中验证遗漏检出是否减少漏项 |
| `G40-04` | 错了谁发现 | 逐产物 `L2` 签收（`round/verify`）、显式 RFC 3339 `as_of` 时间观察与来源撤回影响预览 | 需在真实复核流程中验证审阅负担与清晰度 |
| `G40-05` | 代价谁承担 | 可比回合观察、`0 ≠ unset` 人工分钟分离、本地推理总成本 `unknown` 与自记账本边界标注 | 需由产品负责人确认真实核算中无误导性指标 |
| `G40-06` | 代价谁承担 | 离线留样改进预览守卫，硬拒绝篡改目标主体、权限、预算或验收标准的候选规则 | 仅覆盖只读预览；生产 RSI 仍受 `G40-R1` 锁定 |
| `G40-07` | 工程易用性与纵深安全 | 多轮流式 Agent 线程运行时（SSE 实时流式、**10 个 `L0ReadOnly` 工具**含频道消息/日程/OA审批/试点状态、**7 种可审核动作（1 `L1` 提醒 + 6 `L2` 受治理变更含创建日程与发布频道消息）**、`personal.opc_overview` 主单位 `*_formatted` 防百倍误读、零 `innerHTML` 流式 Markdown 渲染、跨模块深链接直达、线程生命周期控制与 `409` 未决审批守卫、内联 `L1/L2` 审批挂起与 `--authority-dir` 重验、SHA-256 `ThreadReceiptBundle` 回执包与确定性只读回放）、全栈协同补全与统一通知（`GET /api/notifications` 成员隔离聚合、升级版 `⌘K` 命令面板、文档 `.md` 导出与安全预览、云盘重命名与白名单预览、日历批量 `.ics` 导出）、桌面托盘治理（`desktop-tauri` 仅管理受控本地子进程、`launcher_prefs.json` 偏好与实时探测徽标）、`PilotEvidencePack` 工程试点证据包导出（`GET /api/personal/pilot/evidence-pack`，明确标注 `human_signoff_status = "unverified_engineering_evidence_pack_not_track_b_signoff"` 并保持 `0 / 217` 不变）、独立 `#settings` 设置中心与首次启动引导、多厂商/公司默认模型配置，以及 P1 安全加固（连接时 DNS 钉扎、同源密钥自动清理、非破坏性局部补丁、备份导出密钥脱敏） | 需在真实每日自用中检验日常启动、多轮交互与安全运维流畅度；`PilotEvidencePack` 仅为筹备 `G40-H1/H2` 的工程导出，不替代 `0 / 217` 真实人工签收 |

#### B. 当前阻塞真实门控（Pending Owner Sign-Off）

| 节点 | 关联映射 | 签收条件（不可用合成数据替代） | 当前状态 |
| --- | --- | --- | --- |
| **`G40-H1`** | `W164` / `C01` | 产品负责人正式书面签收试点范围、目标基线、禁用红线及成本/账本诚实口径 | **待签收（Blocking）** |
| **`G40-H2`** | `W165` / `C03` | 产品负责人在**跨至少 10 个工作日**的真实周期内，完成 **2 份不同的真实自营交付**与完整复盘签收 | **待签收（Blocking）** |

#### C. 锁定后置扩展（Locked Until `G40-H1` & `G40-H2` Signed Off）

| 节点 | 关联映射 | 解锁后目标能力 | 锁定状态 |
| --- | --- | --- | --- |
| **`G40-R1`** | `W166` | 受约束 RSI 正式启用（基于经批准的独立纠错/留样数据集，严守第 3.5 节五条红线） | 锁定（等待 `H1` + `H2`） |
| **`G40-X1`** | `T32` / `W167` / `C06` | 真实资源、能耗与货币成本计量接入（仅用真实测量值替代 `unknown`） | 锁定（等待 `H1` + `H2`） |
| **`G40-X2`** | `W169` / `C10` | 多人真实协作交接与跨自然人独立复核签收体系 | 锁定（等待 `H1` + `H2`） |
| **`G40-X3`** | `W170` / `C12` | 权威外部实收对账（连接可核验的外部账单/回执凭证，严格区分内部自记账本） | 锁定（等待 `H1` + `H2`） |

---

## 五、对外呈现与路线图同步规范

1. 任何 README、Roadmap 图表（[`docs/ROADMAP.md`](ROADMAP.md) / [`docs/assets/roadmap.svg`](assets/roadmap.svg)）、发布说明或 AI 代理汇报，都必须严格区分 **Track A（工程交付）** 与 **Track B（217 节点真实签收账本）**。
2. 严禁把自动化测试通过数、代码覆盖率或工程阶段完成度折算为「人工已签收」或「商业进度百分比」。
3. 所有公开文档、测试夹具与示例均遵守洁净室规范：不含真实个人姓名、本机绝对路径、私有机器配置、私有会话 ID 或 RFC 1918 私网地址，统一使用中性公开角色称谓（`Project Owner` / 产品负责人、`local host` / 本机）与 RFC 5737 / RFC 2606 占位符。
