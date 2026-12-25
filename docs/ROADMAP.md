# Workdeck × Trestle · Visual Roadmap

> **真正的 1.0.0 里程碑 = 本人每天可用本地 oMLX 作为个人助理 + OPC 经营工作台稳定运行**  
> 当前进度：**Stage 5 工程已落地 → 进入本人日常自用验收（90%）**（工程基线 `v1.0.0`，自用门槛 **5/6**，更新时间 `2026-12-25`）

![Workdeck Visual Roadmap](assets/roadmap.svg)

---

## 阶段演进图（Mermaid）

```mermaid
flowchart LR
    S1["S1 底座与团队办公 (100% · 已完成)"]
    S2["S2 个人台与受控RSI (100% · 已完成)"]
    S3["S3 随手记与OPC回合 (100% · 已完成)"]
    S4["S4 治理与防回滚锚点 (100% · 已完成)"]
    S5["S5 每天自用 (oMLX) (80% · 可自用验收)"]
    S1 --> S2 --> S3 --> S4 --> S5
    style S1 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S2 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S3 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S4 fill:#dafbe1,stroke:#1a7f37,color:#1f2328
    style S5 fill:#ddf4ff,stroke:#0969da,stroke-width:3px,color:#1f2328
```

---

## 「本人每天自用」6 大硬门槛（5 / 6）

- [x] **01 · 通用本地 oMLX Agent 执行与 L1/L2 真落地** — 7 类任务 + 5 类可审批真执行动作 + 离线回退
- [x] **02 · 主动式个人助理节律（提醒 / 晨报 / 晚报）** — 30s 后台调度 + WS 推送 + 原生系统通知
- [x] **03 · OPC 客户管道与哈希链收支账本闭环** — 6 阶段 CRM + SHA-256 现金流 + 应收/净利汇总
- [x] **04 · 跨模块一键交办与快捷收集入口** — 邮件/文档一键交办 oMLX + Cmd/Ctrl+Shift+N
- [x] **05 · 桌面端与脚本零配置防回滚自用** — 自动挂载 sibling authority-anchor + 实时 oMLX 探测
- [ ] **06 · 本人 2–4 周真实日常自用验收** — 进入真实自用磨合期，按实际体感打磨后发新包

---

## 各阶段详细交付与剩余项

| 阶段 | 状态 | 进度 | 已在代码与 CI 中落地 | 剩余事项 |
| --- | --- | :---: | --- | --- |
| **S1 · 底座与团队办公** | 已完成 | `100%` | • Trestle 1.0.0（27 crates：Cordon L0–L3、Waybook、Weir、Telepane、Workgraph、Ferry、Tallier）<br>• Workdeck 11 模块团队办公（IM/邮件/云盘/文档/看板/OA/WebRTC/域名与邮件 Agent 运维）<br>• Server + Desktop Tauri 2 + Android 会议平板 APK 三端 Release 流水线与 6/6 全绿 CI | —（已完成） |
| **S2 · 个人台与受控RSI** | 已完成 | `100%` | • 私有「今天」与「我的看板」（与团队搜索/MCP 严格隔离）<br>• 独立留样对照回放、退回修改、L2 确认启用与历史版本回滚<br>• Tallier 硬件 BOM / 备料与成本试算 | —（已完成） |
| **S3 · 随手记与OPC回合** | 已完成 | `100%` | • 私有随手记、分类复盘学习与 L2 Forget 遗忘清除<br>• 本机 oMLX 动态 /v1/models 探测、多模型切换与 settings.json 内存擦除读取<br>• OPC 经营回合规划、结转、复盘与 Cmd/Ctrl+Shift+N 全局快捷直达 | —（已完成） |
| **S4 · 治理与防回滚锚点** | 已完成 | `100%` | • 物理隔离 --authority-dir（Ed25519 签名头 + SHA-256 哈希链），实测拦截快照回滚<br>• G0 价值 → G5 行动 6 级目标链声明、校验与撤回级联阻断<br>• oMLX Agent 委派支持绑定已确认 G0–G5 目标链，遇回滚或撤回 fail-closed 拒执行 | —（已完成） |
| **S5 · 每天自用 (oMLX)** | 可自用验收 | `80%` | • 通用本地 oMLX Agent 执行台：7 类任务 + 跨模块上下文 + 5 类动作 L1/L2 批准真落地（离线优雅回退）<br>• 主动助理节律：30s 后台定时提醒调度器 + WS 推送 + 系统原生通知 + oMLX 晨报/晚间复盘<br>• OPC 客户管道（Lead→Paid）与 SHA-256 哈希链收支账本 + 多币种净利/应收/免费本机 Token 统计<br>• 邮件/文档一键「交给 oMLX 助理」+ 桌面端零配置自动挂载独立 authority-anchor | • 本人 2–4 周真实个人事务与 OPC 项目日常自用验收，按真实体感打磨细节后再切自用正式版包 |

---

## 如何保持 Roadmap 与代码同步

本页面与 `docs/assets/roadmap.svg` 均由 [`docs/roadmap.json`](roadmap.json) 自动生成，并由 GitHub Actions CI 通过 `--check` 强制校验同步：

```bash
# 每次完成里程碑更新后编辑 docs/roadmap.json，然后运行：
python3 scripts/render_roadmap.py

# CI 校验（若未重新渲染则报错）：
python3 scripts/render_roadmap.py --check
```
