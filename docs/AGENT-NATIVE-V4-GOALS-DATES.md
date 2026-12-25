# V4 · 本人定义的目标声明与明确日期观察

> **1.0.0 GA 更新**：Workdeck `1.0.0` 已正式支持完整 **`G0–G5`** 本人目标声明链，并新增可选的物理隔离 Ed25519 哈希链权威锚（`--authority-dir` → `detached_authority_verified` / `rollback_detected`）；未配置 `--authority-dir` 时保持下文所述的保守默认行为（`currentness_unknown` / `independent_head_unavailable`），且目标评审绝不自动签发执行授权（`execution_authorization_issued=false`）。详见文末「1.0.0 GA 更新说明」。

这是目标治理技术试点，不代表生产信任锚已完成或所有目标都已定义。新个人工作区保持空白；不会从项目、旧回合、笔记或模型推测自动生成使命或战略。仅配置本人的自营项目时可登记声明，不会改真实用户的数据。

## 目标出处和版本

在自营工作台依次登记 G0 价值、G1 使命、G2 战略、G3 阶段候选。G0–G2 由正在签入的本人账户定义；G3 本次也由本人录入候选，不假装已经运行独立 Agent 提议。G4/G5 任务和具体行动的目标链尚未接入，现有普通/治理任务不从这些声明获得执行权。

每项登记用途、验收标准、内部读取/离线草稿/确定性检查的最大建议边界、启动硬上限及选填本人人工计划分钟。服务端从实际当前本人账户与 OPC 项目确定 scope、成本责任人、受益人、数据项目引用及来源版本。它不是执行凭证。子级需要上一层已记录本人确认的精确版本，不能扩展数据范围、受益者、效果或次数上限，也不会替换父级验收标准；各层标准分别保存。新稿不自动确认。

- 提议是 L1 私有可撤销草稿；本人确认和撤回各须独立 L2。
- 同一目标更新保留旧版本、声明与历史本人确认。父级新版本、撤回或未确认后，其下级显示旧链/不可继续确认，必须重新登记明确父版本并再获本人确认。不会将旧日期或历史签收补成新版本的许可。
- 「本人已记录确认」是服务端受认证会话下真实的 L2 记录，不证明另一个人审核，也不证明独立最新日志仍有效。
- 只读核查接入 Trestle GoalChain 守卫，但现宿主没有独立、防回滚的最新可信水位。实际有声明时返回 currentness_unknown，空白返回 unmodeled，不授权执行、不升级权限。即使还原旧快照中的历史本人确认也不会改变此结论。将来必须由宿主在可信日志、最新权限、数据版本与所有祖先确认均可验证时才可能得到完整只读评审；完整评审仍非执行授权。

## 明确日期的内部签收观察

在「含独立期望清单」规划回合，可选填写明确 RFC3339 日期（例如 `2027-01-10T17:00:00+08:00`）。无时区、未知 offset、相对/模糊时间或不合法日期不可冒充已批准日期；可以留空表示未设期限。批准时日期被规范化为 UTC，与独立清单和特定所选任务一起冻结。期限仅针对本轮所选任务的内部治理签收；未选期望仍列出遗漏，但不会推断它们存在同一个实际截止承诺。

在回合中或历史上明确输入 as_of 日期/offset 查看截至该时点已登记的记录。当观察早于契约批准时没有可评估的义务；没有明确日期则显示时间未设/未决。已生成而未签收草稿是待复核；退回、取消或结束后未签旧稿仍不算通过。正确完成、迟到和无已登记证据按明确时点判断；没有证据不等同于现实世界没有发生。晚录证据不回写先前的观察。

本产品的内部签收时刻与录入时刻来自同一个由宿主写入的事件，因此只证明本地工作区在该时点记录了内部验收。该路径没有外部发生时间、迟采证或客户履约的独立来源；Trestle 纯核可表示这些区别，但 Workdeck 不虚构任何外部晚录事件。观察时点晚于加载记录时明确只按当前加载记录静态推演，不能当未来事实。此处不读取机器当前钟推断用户意思、不创建提醒/日历、更不自动执行任务。

## 接口

- GET /api/personal 提供 goal_declarations、dated_preview，desk.goals 是私人声明版本列表。
- `{kind:"goal",input:{type:"propose",revises:null,level:"g0",parent:null,purpose,criteria,effects,max_starts,planned_minutes}}`：L1，只从当前账号/项目创建草稿。revises、parent 用 {id,version} 精确引用。effects 仅有 internal_read、offline_draft、deterministic_check。
- `goal/approve`、`goal/withdraw`（L2）：{type,id,version}。严格拒绝自报 actor、批准结果或读写权限。
- POST /api/personal/goal-review（L0）：{id,version} 或 {}。返回加载状态与 pure chain report、execution_authorization_issued=false。独立可信当前性无法核对。
- `round/open_accounted` 可选 deadline（null 或明确 RFC3339 offset）。旧记录无该字段仍可读，保留其原绑定摘要。
- POST /api/personal/dated-preview（L0）：{round_id,as_of}，返回只读时间观察、时点边界与所选义务的 dated report。没有触发器/提醒或签收接口，不能补写历史，更不能作为对外履约证据。

## 1.0.0 GA 更新说明（G0–G5 全链与独立 `--authority-dir` 权威锚）

自 **Workdeck `1.0.0` GA** 起，本能力在保留上述保守默认边界的基础上完成以下两项正式升级：

1. **完整支持 `G0–G5` 本人目标声明链**：除原有的 `G0`（价值）、`G1`（使命）、`G2`（战略）、`G3`（阶段）外，现已支持 **`G4`（任务）** 与 **`G5`（具体行动）** 声明层级。每一层仍严格遵循单调父级收敛约束（不得扩展父级数据范围、受益人、效果集合、启动次数或计划分钟上限）、精确父版本依赖与独立 L2 确认/撤回，各层验收标准分别保留。
2. **可选物理隔离的 Ed25519 哈希链独立权威锚（`--authority-dir` / `WORKDECK_AUTHORITY_DIR`）**：
   - 启用 `--authority-dir` 后，`AuthorityAnchorManager`（基于 `workgraph_schema::authority_log` 与 `DetachedAnchorStore`）将 Ed25519 签名头和 SHA-256 哈希链 `AuthorityRecord` 日志写入与 `--data-dir` 物理分离的目录（Unix `0700`/`0600` 权限；若两目录重叠、互嵌或通过符号链接指向同一路径，服务端启动即 fail-closed 拒绝）。
   - 每次调用 `POST /api/personal/goal-review` 都会从磁盘重新验签并校验完整 SHA-256 链及防回滚水位，再驱动 `workgraph_schema::goal_chain::inspect_chain` 进行只读核查：校验通过时返回 `trust_state: "detached_authority_verified"`；若加载的工作区快照滞后于、冲突于或试图回滚当前权威水位，则 fail-closed 返回 `trust_state: "rollback_detected"` 与 `report: currentness_unknown`。
   - **未配置 `--authority-dir` 的默认模式保持诚实降级**：继续返回 `trust_state: "independent_head_unavailable"` 与 `report: currentness_unknown`（空白工作区为 `unmodeled`），绝不以工作区快照自证当前性。

> **运维与安全铁律**：
> - **`--authority-dir` 必须与 `--data-dir` 的日常备份与还原完全隔离**——还原旧版 `--data-dir` 快照时严禁同时覆盖或回退 `--authority-dir`，否则会回滚单调水位并破坏防回滚保护（详见 [docs/DEPLOYMENT.md](DEPLOYMENT.md) 与 [docs/UPGRADING-TO-1.0.md](UPGRADING-TO-1.0.md)）。
> - **目标核查永远不会自动签发执行授权**：即使在 `detached_authority_verified` 状态下完成整条 `G0–G5` 链的只读核查，`POST /api/personal/goal-review` 仍恒定返回 `read_only: true`、`execution_authorization_issued: false`，普通任务或外部执行器不会从目标声明自动获得执行权。

## 尚未完成的真实前置条件

将 `G4`/`G5` 声明自动转化为外部执行凭证、真实用户跨轮价值确认、独立模型提议与评估、外部履约时间源、客户回执与商业门控均不属于本能力范围。不因自动化测试或合成账号运行而自动转为已验收。
