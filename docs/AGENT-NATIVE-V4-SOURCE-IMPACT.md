# V4 · 来源撤回影响预览

> **1.0.0 GA 更新**：Workdeck `1.0.0` 新增可选的物理隔离 Ed25519 哈希链权威锚（`--authority-dir` → `detached_authority_verified` / `rollback_detected`），并支持完整 **`G0–G5`** 目标声明链；未配置 `--authority-dir` 时仍保持下文所述的保守默认行为（`independent_head_unavailable` / `can_resolve=false` / `currentness_unknown`）。详见文末「1.0.0 GA 更新说明」。

**只读预览，不删除数据，不改变历史签收，不授予当前读取或执行权限。** 这一切片不提供持久、防回滚的独立日志水位。工作区备份里的同一个状态不能自己证明它是最新状态。

## 实际个人记录

当前本人账户在某条随手记显示「忘记影响」，或从历史受治理回合的已登记来源显示关联笔记的影响。入口只按本人可信会话加载所属个人记录或此前本人记录的忘记事件。返回记录 ID、加载修订、是否在所加载状态中存在、观察到的忘记事件修订，和以下元数据：
- 当下启用规则依赖它的第一个位置及此后的规则数量（与既有 Forget 截断逻辑对应）；待选规则的当前评估数据可能因删除记录而改变。
- 已建立的治理目标相关回合 ID、批准时的来源修订、历史签收数量。当前加载状态的源版本仍相同则显示「存在但未核实」，修订变化显示「旧引用」，忘记时显示「已撤回」。这些标记不覆盖已批准的历史回合或签收；它们也不是新的授权记录。

此预览不返回原文或摘要，不能确定其他系统中的引用。所有实际响应明确独立高水位不可用、can_resolve=false。即使还原旧快照后笔记再次出现在加载的数据中，也不能凭这份预览给该来源重新授权。现有备份读取或导出机制仍各自遵循其旧接口；并未证明全系统防回滚、正文物理删除或外部派生清除。真实删除仍是原来的独立 L2 Forget 操作，需另行确认；不能把一次影响预览用作批准。

## 合成演示

使用固定合成来源→文档→交付依赖图及无关来源，运行 Trestle 真实 RevocationGraph 内核。展示撤回传播到依赖项、无关项保留；缺少日志、同代日志回滚到旧前缀、撤回后试图读取派生正文都被拒绝。所有合成记录和水位属于测试数据，不能冒充生产的可信日志服务或用户批准。

## 接口

GET /api/personal source_impact_preview 标示可用。POST /api/personal/source-impact（L0）接受 `{mode:"actual",note_id}` 或 `{mode:"fixture"}`，不接受头部、水位、正文、责任、授权或删除指令等额外字段。未知/别人的记录不返回内容。所有成功响应 read_only=true、action_taken=false、can_resolve=false。

## 1.0.0 GA 更新说明（独立 `--authority-dir` 防回滚校验与 `G0–G5` 协同）

自 **Workdeck `1.0.0` GA** 起，服务端支持配置物理隔离的 Ed25519 哈希链独立权威锚（`--authority-dir` / `WORKDECK_AUTHORITY_DIR`，与完整 `G0–G5` 目标声明链共用同一 `AuthorityAnchorManager`）：

- **启用 `--authority-dir` 时**：`POST /api/personal/source-impact`（`mode: "actual"`）会重新验签磁盘上的 Ed25519 权威头与 SHA-256 `AuthorityRecord` 链，检查工作区快照序号的防回滚水位，并对照实时 `RevocationGraph` 审计该笔记的撤回状态：
  - 若当前笔记修订在独立权威日志中有效且未发生回滚，返回 `evidence_kind: "detached_authority_log"`、`trust_state: "detached_authority_verified"`（仍严格保持只读元数据预览，不返回任何正文）。
  - 若从旧备份还原的 `--data-dir` 快照仍包含已在独立权威日志中撤回或已被新修订取代的笔记，或快照水位滞后于权威头，接口立刻 fail-closed 返回 `trust_state: "rollback_detected"`、`can_resolve: false`，并将已撤回笔记及关联回合状态标记为 `withdrawn`，绝不信任被回滚的快照。
- **未配置 `--authority-dir` 的默认模式保持诚实降级**：所有实际记录预览继续返回 `trust_state: "independent_head_unavailable"`、`can_resolve: false`，未变更本地修订仍标记为 `present_unverified`（配套目标链评审为 `currentness_unknown`）。

> **运维与安全铁律**：
> - **`--authority-dir` 必须与 `--data-dir` 物理分离，且严禁纳入 `--data-dir` 快照一起还原覆盖**；否则回滚旧工作区快照时会同步回退权威水位，使防回滚检测失效（详见 [docs/DEPLOYMENT.md](DEPLOYMENT.md) 与 [docs/UPGRADING-TO-1.0.md](UPGRADING-TO-1.0.md)）。
> - `POST /api/personal/source-impact` 始终是只读元数据预览（`read_only: true`、`action_taken: false`），不替代独立 L2 `Forget` 确认，也不证明外部系统已完成物理清除；配套的 `G0–G5` 目标评审同样绝不自动签发执行授权（`execution_authorization_issued=false`）。

后续若对接外部检索、第三方导出或跨系统派生清除，仍须由各外部消费者按各自信任边界校验当前状态与访问许可，不允许从工作区备份自身构造可信头。
