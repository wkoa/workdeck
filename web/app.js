// SPDX-License-Identifier: MIT OR Apache-2.0
// Workdeck Agent-Native Office Workspace, WebRTC Meetings & Conference Panel Console
// Clean-room ES Module: builds ALL dynamic DOM exclusively via createElement + textContent.

'use strict';

import { createPersonalDesk } from './personal.js';
import { createSettingsCenter } from './settings.js';
import { renderSafeMarkdownNodes } from './agent_thread.js';
let personalDesk;
let settingsCenter;

// ============================================================================
// Constants & TPVF Binary Video Frame Codec (telepane-proto / TelepaneFrameCodec.kt)
// ============================================================================

const TPVF_MAGIC = new Uint8Array([0x54, 0x50, 0x56, 0x46]); // "TPVF"
const TPVF_VERSION = 1;
const TPVF_CODEC_H264 = 0;
const TPVF_CODEC_VP8 = 1;
const TPVF_CODEC_JPEG = 2;
const TPVF_HEADER_BYTES = 40;
const TPVF_MAX_PAYLOAD_BYTES = 512 * 1024;
const TPVF_MAX_DIMENSION_PX = 7680;

const VALID_VIEWS = [
  'today',
  'messenger',
  'mail',
  'docs',
  'drive',
  'tasks',
  'approvals',
  'calendar',
  'panels',
  'copilot',
  'infra',
  'directory',
  'settings',
];

const QUICK_EMOJIS = ['👍', '✅', '🚀', '👀', '❤️'];
const KANBAN_COLUMNS = ['backlog', 'in_progress', 'in_review', 'done'];

const RISK_META = {
  l0_read_only: { code: 'L0', labelEn: 'L0 Read-Only', labelZh: 'L0 只读', pillClass: 'risk-l0', btnClass: 'tier-l0' },
  l1_reversible_draft: { code: 'L1', labelEn: 'L1 Reversible', labelZh: 'L1 可逆', pillClass: 'risk-l1', btnClass: 'tier-l1' },
  l2_human_consent: { code: 'L2', labelEn: 'L2 Ed25519 HITL', labelZh: 'L2 人工签批', pillClass: 'risk-l2', btnClass: 'tier-l2' },
  l3_forbidden: { code: 'L3', labelEn: 'L3 Hard-Deny', labelZh: 'L3 硬拒绝', pillClass: 'risk-l3', btnClass: 'tier-l3' },
};

// ============================================================================
// Bilingual i18n Dictionary (English / 中文)
// ============================================================================

const I18N = {
  en: {
    skipToMain: 'Skip to main workspace',
    brandTagline: 'Agent-Native Office Suite',
    'nav.today': 'Today',
    'auth.personal': 'Personal workspace · start with Today',
    'nav.messenger': 'Messenger',
    'nav.mail': 'Enterprise Mail',
    'nav.docs': 'Docs & Wiki',
    'nav.drive': 'Team Drive',
    'nav.tasks': 'Tasks & Kanban',
    'nav.approvals': 'Approvals',
    'nav.calendar': 'Calendar & Meetings',
    'nav.panels': 'Panels & Casting',
    'nav.copilot': 'Copilot, SOPs & Audit',
    'nav.infra': 'Servers & Domains',
    'nav.directory': 'Directory & Admin',
    'nav.settings': 'Settings',
    'settings.title': 'Settings',
    'settings.subtitle': 'Manage personal workspace preferences, AI model providers, organization defaults, and security governance.',
    'kpi.panelsOnline': 'Panels Online',
    'kpi.pendingApprovals': 'Pending Approvals',
    'kpi.sopGates': 'SOP Gates',
    'kpi.auditChain': 'Audit Chain',
    'topbar.searchPlaceholder': 'Search messages, mail, docs, drive, tasks, meetings, panels...',
    'topbar.switchPersona': 'Switch demo persona',
    'topbar.signOut': 'Sign Out',
    'topbar.signIn': 'Sign In',
    'topbar.menuOpen': 'Open workspace navigation',
    'topbar.menuClose': 'Close workspace navigation',
    'topbar.notifyOn': 'Alerts On',
    'topbar.notifyOff': 'Alerts',
    'topbar.notifyTooltip': 'Toggle browser notifications for background messages & L2 approvals',
    'topbar.totpBtn': '2FA',
    'topbar.totpActive': '2FA ✓',
    'topbar.shortcutsTitle': 'Keyboard shortcuts (?)',
    'status.connecting': 'Connecting...',
    'status.demoMode': 'Demo Mode',
    'status.persistentMode': 'Persistent Mode',
    'status.unreachable': 'Server Unreachable',
    'status.onlineSuffix': 'online',
    'status.offlineBanner': 'Offline mode — showing cached Workdeck shell. Reconnect to sync workspace changes.',
    'status.backOnline': 'Network connection restored.',
    'theme.auto': 'Auto',
    'theme.light': 'Light',
    'theme.dark': 'Dark',
    'common.refresh': 'Refresh',
    'common.create': 'Create',
    'common.save': 'Save',
    'common.cancel': 'Cancel',
    'common.close': 'Close',
    'common.send': 'Send',
    'common.delete': 'Delete',
    'common.all': 'All',
    'common.copy': 'Copy',
    'common.copied': 'Copied',
    'notify.enabled': 'Browser notifications enabled for background messages & L2 approvals.',
    'notify.disabled': 'Browser notifications muted.',
    'notify.blocked': 'Browser notifications are blocked in site permissions.',
    'notify.unsupported': 'This browser does not support desktop notifications.',
    'messenger.title': 'Messenger',
    'messenger.subtitle': 'Real-time channels, direct messages, threaded discussions, emoji reactions, file attachments, and interactive Workgraph cards.',
    'messenger.sync': 'Sync Messages',
    'messenger.channels': 'Channels',
    'messenger.newChannelBtn': '+ Channel',
    'messenger.channelName': 'Channel Name',
    'messenger.channelTopic': 'Topic',
    'messenger.channelVisibility': 'Visibility',
    'messenger.public': 'Public',
    'messenger.private': 'Private',
    'messenger.directMessages': 'Direct Messages',
    'messenger.startDmBtn': '+ DM',
    'messenger.pickMember': 'Select teammate',
    'messenger.openDm': 'Open Chat',
    'messenger.onlineNow': 'Online Presence',
    'messenger.messageLabel': 'Message',
    'messenger.composerPlaceholder': 'Write a message, @mention a teammate, or reference workgraph://...',
    'messenger.attachFile': 'Attach File',
    'messenger.sendBtn': 'Send Message',
    'messenger.sendShortcutHint': '⌘/Ctrl + Enter to send',
    'messenger.editChannelBtn': 'Edit Topic',
    'messenger.channelUpdated': 'Channel updated.',
    'messenger.threadTitle': 'Thread Replies',
    'messenger.replyPlaceholder': 'Reply in thread...',
    'messenger.replyBtn': 'Reply',
    'messenger.emptyChannel': 'No messages in this channel yet. Start the conversation below.',
    'messenger.deletedMsg': '[Message deleted]',
    'messenger.repliesLabel': 'replies',
    'messenger.replyAction': 'Reply',
    'messenger.typing': 'is typing...',
    'messenger.loadOlder': 'Load older messages',
    'messenger.loadingOlder': 'Loading older messages...',
    'messenger.uploadTooLarge': 'Attachment exceeds the 64 MiB streaming upload limit.',
    'docs.title': 'Docs & Wiki',
    'docs.subtitle': 'Dual-representation Workgraph documents with atomic block patches, revision history, comments, and bidirectional entity backlinks.',
    'docs.reload': 'Reload Docs',
    'docs.spaces': 'Doc Spaces',
    'docs.newSpaceBtn': '+ Space',
    'docs.spaceName': 'Space Name',
    'docs.spaceDesc': 'Description',
    'docs.documents': 'Documents',
    'docs.importTitle': 'Import / Create Markdown',
    'docs.docIdLabel': 'Document Entity ID',
    'docs.docIdHint': 'Lowercase alphanumeric, hyphens, underscores, or dots.',
    'docs.markdownLabel': 'Markdown Content',
    'docs.importBtn': 'Import Markdown',
    'docs.selectDoc': 'Select a document',
    'docs.tabBlocks': 'Blocks',
    'docs.tabMarkdown': 'Markdown',
    'docs.tabHistory': 'History',
    'docs.tabPreview': 'Preview',
    'docs.tabSplit': 'Split',
    'docs.exportMdBtn': '⬇ Export .md',
    'notif.title': 'Notifications',
    'search.hintNav': 'Navigate',
    'search.hintOpen': 'Open / Run',
    'search.hintClose': 'Close',
    'drive.previewBtn': 'Preview',
    'drive.renameFolderTitle': 'Rename Folder',
    'docs.toOmlxBtn': '✨ Ask Agent',
    'docs.blockType': 'Block Type',
    'docs.blockHeading': 'Heading',
    'docs.blockParagraph': 'Paragraph',
    'docs.blockChecklist': 'Checklist',
    'docs.blockCode': 'CodeFence',
    'docs.blockCallout': 'Callout',
    'docs.blockContent': 'Content',
    'docs.blockPlaceholder': 'Append block atomically via DocumentPatch...',
    'docs.addBlockBtn': 'Add Block',
    'docs.commentsTitle': 'Comments',
    'docs.commentPlaceholder': 'Leave a review comment on this document...',
    'docs.postCommentBtn': 'Comment',
    'docs.backlinksTitle': 'WorkspaceGraph Backlinks',
    'docs.refreshGraph': 'Refresh',
    'docs.incoming': 'Incoming References',
    'docs.outgoing': 'Outgoing References',
    'docs.noHistory': 'No revision history recorded yet.',
    'docs.noComments': 'No comments yet.',
    'tasks.title': 'Tasks & Kanban',
    'tasks.subtitle': 'Track deliverables across Backlog, In Progress, In Review, and Done with live WebSocket sync.',
    'tasks.newTask': 'New Task',
    'tasks.taskTitle': 'Task Title',
    'tasks.titlePlaceholder': 'e.g., Prepare Q2 Android panel OTA checklist',
    'tasks.priority': 'Priority',
    'tasks.assignee': 'Assignee',
    'tasks.unassigned': 'Unassigned',
    'tasks.dueDate': 'Due Date',
    'tasks.status': 'Column',
    'tasks.createBtn': '+ New Task',
    'tasks.prioLow': 'Low',
    'tasks.prioMedium': 'Medium',
    'tasks.prioHigh': 'High',
    'tasks.prioUrgent': 'Urgent',
    'tasks.colBacklog': 'Backlog',
    'tasks.colInProgress': 'In Progress',
    'tasks.colInReview': 'In Review',
    'tasks.colDone': 'Done',
    'tasks.emptyCol': 'No tasks here',
    'tasks.dragHint': 'Drag card to another column or use arrow buttons',
    'approvals.title': 'Approvals Center',
    'approvals.subtitle': 'Multi-stage enterprise OA workflows (Leave, Expense, Procurement, Access) unified with Cordon L2 Ed25519 human consent.',
    'approvals.tabOa': 'OA Business Approvals',
    'approvals.tabCordon': 'Cordon L2 Ed25519 HITL',
    'approvals.submitTitle': 'Submit Approval Request',
    'approvals.templateLabel': 'Template',
    'approvals.requestTitle': 'Request Title',
    'approvals.titlePlaceholder': 'e.g., Conference room wireless cast dongle procurement',
    'approvals.stage1Approver': 'Stage 1 Approver',
    'approvals.stage2Approver': 'Stage 2 Approver (Optional)',
    'approvals.noneOptional': 'None (1-stage approval)',
    'approvals.submitBtn': 'Submit Request',
    'approvals.workflowList': 'Approval Workflows',
    'approvals.statusFilter': 'Status',
    'approvals.statusPending': 'Pending',
    'approvals.statusApproved': 'Approved',
    'approvals.statusRejected': 'Rejected',
    'approvals.statusCancelled': 'Cancelled',
    'approvals.approveBtn': 'Approve',
    'approvals.rejectBtn': 'Reject',
    'approvals.withdrawBtn': 'Withdraw',
    'approvals.commentPlaceholder': 'Decision comment (optional)...',
    'approvals.emptyOa': 'No OA approval requests match this filter.',
    'approvals.cordonHeading': 'Pending Cordon L2HumanConsent Challenges',
    'approvals.cordonDesc': 'Sensitive conference panel and system actions require single-use Ed25519 approval tickets signed strictly inside Rust.',
    'approvals.emptyCordon': 'No pending Cordon L2 consent challenges. Invoke any L2 action on a conference panel or via Copilot to test Ed25519 HITL approval.',
    'approvals.reviewSignBtn': 'Review & Sign Ed25519 Ticket',
    'calendar.title': 'Calendar & Video Meetings',
    'calendar.subtitle': 'Schedule conflict-checked conference rooms, manage attendee RSVPs, and join live multi-party WebRTC video & screen-share rooms.',
    'calendar.instantMeeting': 'Start Instant Video Room',
    'calendar.exportIcsBtn': '⬇ Export .ics',
    'calendar.scheduleTitle': 'Schedule Meeting & Room',
    'calendar.eventTitle': 'Meeting Title',
    'calendar.titlePlaceholder': 'Weekly Architecture & Panel Sync',
    'calendar.agenda': 'Agenda / Notes',
    'calendar.agendaPlaceholder': 'Optional agenda items...',
    'calendar.startTime': 'Start Time',
    'calendar.endTime': 'End Time',
    'calendar.roomPanel': 'Conference Room Panel (Conflict-Checked)',
    'calendar.noRoomPanel': 'Online only (no physical room panel)',
    'calendar.attendees': 'Attendees',
    'calendar.scheduleBtn': 'Schedule Meeting',
    'calendar.agendaHeading': 'Upcoming Meetings',
    'calendar.emptyAgenda': 'No meetings scheduled yet. Create one on the left.',
    'calendar.joinVideo': 'Join Video Meeting',
    'calendar.castToPanel': 'Cast to Room Panel',
    'calendar.rsvpAccepted': 'Accept',
    'calendar.rsvpTentative': 'Tentative',
    'calendar.rsvpDeclined': 'Decline',
    'calendar.rescheduleBtn': 'Reschedule',
    'calendar.saveReschedule': 'Save Schedule',
    'calendar.rescheduled': 'Meeting rescheduled.',
    'calendar.invalidRange': 'End time must be after start time.',
    'meeting.copyCode': 'Copy Room Code',
    'meeting.leave': 'Leave Meeting',
    'meeting.micOn': 'Mic On',
    'meeting.micMuted': 'Mic Muted',
    'meeting.camOn': 'Camera On',
    'meeting.camOff': 'Camera Off',
    'meeting.shareScreen': 'Share Screen',
    'meeting.stopShare': 'Stop Share',
    'meeting.raiseHand': 'Raise Hand',
    'meeting.lowerHand': 'Lower Hand',
    'meeting.chatTitle': 'In-Meeting Chat',
    'meeting.chatPlaceholder': 'Message participants...',
    'panels.title': 'Conference Panels & Casting',
    'panels.subtitle': 'Real-time Telepane screen viewer, remote touch & Android key control, 40-byte TPVF wireless screen casting, Cordon L0–L3 policy controls, and Weir APK OTA verification.',
    'panels.refreshFleet': 'Refresh Fleet',
    'panels.provisionBtn': 'Provision Panel (JSON / ADB)',
    'panels.fleet': 'Panel Fleet',
    'panels.noPanelSelected': 'No panel selected',
    'panels.castCode': 'Cast Code',
    'panels.sessionCluster': 'Session',
    'panels.reconnectWs': 'Reconnect WS',
    'panels.requestConsent': 'Request Consent',
    'panels.approveDemoConsent': 'Approve Demo Consent',
    'panels.revokeSession': 'Revoke Session',
    'panels.castCluster': 'Wireless Cast (TPVF)',
    'panels.presenterName': 'Presenter name',
    'panels.castScreen': 'Cast Screen',
    'panels.castDemo': 'Cast Demo Slide',
    'panels.prevSlide': 'Prev Slide',
    'panels.nextSlide': 'Next Slide',
    'panels.stopCast': 'Stop Cast',
    'panels.textInputPlaceholder': 'Type text sequence to send to panel...',
    'panels.sendText': 'Send Text',
    'panels.cordonHeading': 'Cordon Policy Actions (L0–L3)',
    'panels.cordonDesc': 'L0/L1 auto-execute & audit; L2 requires Ed25519 HITL approval; L3 is hard-denied.',
    'hw.back': 'Back',
    'hw.home': 'Home',
    'hw.recents': 'Recents',
    'hw.volDown': 'Vol −',
    'hw.volUp': 'Vol +',
    'hw.mute': 'Mute',
    'hw.wake': 'Wake',
    'hw.inputSource': 'Input Source',
    'hw.power': 'Power',
    'ota.heading': 'Weir Android APK OTA Verifier',
    'ota.desc': 'Ed25519 signature, channel, monotonic versionCode, min_sdk & pinned cert check.',
    'ota.loadDemo': 'Load Signed Demo',
    'ota.currentVer': 'Current SemVer',
    'ota.currentCode': 'Current versionCode',
    'ota.deviceSdk': 'Device API Level',
    'ota.packageName': 'Expected Package Name',
    'ota.certPin': 'Pinned APK Signing Cert SHA-256',
    'ota.manifestJson': 'Signed Release Manifest JSON',
    'ota.manifestPlaceholder': 'Click "Load Signed Demo" to fetch a live Ed25519-signed Weir manifest...',
    'ota.verifyBtn': 'Verify OTA Manifest',
    'ota.testDowngrade': 'Test Downgrade Block',
    'ota.testBadCert': 'Test Bad Cert Pin',
    'copilot.title': 'AI Copilot, Living SOPs & Audit Chain',
    'copilot.subtitle': 'Policy-governed Workdeck Copilot, external MCP JSON-RPC gateway, Waybook Living SOPs with human_gate checkpoints, and the SHA-256 audit chain.',
    'copilot.refreshAll': 'Refresh SOPs & Audit',
    'copilot.chatTitle': 'Workdeck AI Copilot',
    'copilot.chatDesc': 'Executes every office & panel command strictly through Cordon L0–L3 policies with automatic Ed25519 L2 prompts.',
    'copilot.inputPlaceholder': 'Try /summary, /task ..., /diagnose panel-room-301, /restart panel-room-301, or natural Chinese/English...',
    'copilot.sendBtn': 'Ask Copilot',
    'copilot.welcome': 'Workdeck Copilot ready. Every request runs through Cordon L0–L3 policies and records to the SHA-256 audit chain. Try a quick prompt above!',
    'copilot.engineDeterministic': 'Deterministic Local Engine',
    'copilot.engineLlmPrefix': 'LLM + Cordon Guard',
    'copilot.pillLlm': 'LLM',
    'copilot.pillDeterministic': 'Deterministic',
    'copilot.pillFallback': 'Fallback · Deterministic',
    'mcp.heading': 'External MCP Gateway',
    'mcp.desc': 'Connect external AI agents via JSON-RPC 2.0 over authenticated HTTP.',
    'mcp.endpointLabel': 'Endpoint',
    'mcp.methodsLabel': 'Methods',
    'mcp.securityLabel': 'Policy Guard',
    'mcp.securityDesc': 'Inherits authenticated user RBAC scopes + Cordon L0–L3 audit chain',
    'mcp.probeBtn': 'Probe MCP tools/list',
    'mcp.copyUrl': 'Copy Endpoint URL',
    'sops.catalogHeading': 'Waybook SOP Catalog',
    'sops.catalogDesc': 'Execute allowlisted procedures against a target conference panel.',
    'sops.targetPanel': 'Target Panel',
    'sops.pendingHeading': 'Suspended Human Gates',
    'sops.pendingDesc': 'Review checkpoints paused at human_gate before resuming execution.',
    'sops.traceHeading': 'Latest SOP Execution Trace',
    'sops.runBtn': 'Run SOP',
    'sops.approveResume': 'Approve & Resume',
    'sops.rejectEscalate': 'Reject & Escalate',
    'audit.heading': 'Tamper-Evident SHA-256 Audit Chain',
    'audit.desc': 'Every L0–L3 action invocation, consent challenge, approval, and denial is cryptographically hash-chained.',
    'audit.verifyBtn': 'Verify SHA-256 Chain',
    'audit.exportBtn': 'Export Audit NDJSON',
    'audit.openApiLink': 'OpenAPI 3.1 Spec',
    'audit.caption': 'Cordon SHA-256 hash-chained audit trail',
    'audit.colSeq': 'Seq',
    'audit.colTime': 'Timestamp',
    'audit.colActor': 'Actor',
    'audit.colAction': 'Action',
    'audit.colTier': 'Risk Tier',
    'audit.colOutcome': 'Outcome',
    'audit.colDigest': 'Params Digest',
    'audit.colHash': 'Entry Hash',
    'directory.title': 'Directory & Admin',
    'directory.subtitle': 'Organization structure, RBAC member management, time-bounded team invites, and SHA-256 verified workspace backups.',
    'directory.departments': 'Departments',
    'directory.newDeptName': 'New Department Name',
    'directory.parentDept': 'Parent Department',
    'directory.topLevel': 'Top-level department',
    'directory.addDeptBtn': 'Add Department',
    'directory.backupTitle': 'Verified Workspace Backup',
    'directory.backupDesc': 'Export complete workspace snapshot bundled with a SHA-256 integrity digest.',
    'directory.backupBtn': 'Download SHA-256 Verified Backup',
    'directory.members': 'Organization Members',
    'directory.rbacNote': 'RBAC roles govern Cordon capability scopes across office and conference panel actions.',
    'directory.invitesTitle': 'Team Invite Codes',
    'directory.invitesDesc': 'Generate time-limited, usage-bounded codes for onboarding teammates.',
    'directory.role': 'Role',
    'directory.department': 'Department',
    'directory.ttlHours': 'TTL (hrs)',
    'directory.maxUses': 'Max Uses',
    'directory.createInviteBtn': 'Generate Code',
    'directory.activate': 'Activate',
    'directory.deactivate': 'Deactivate',
    'directory.dmBtn': 'DM',
    'auth.badge': 'Workdeck Identity',
    'auth.title': 'Sign In to Workdeck',
    'auth.subtitle': 'Sign in, create a personal or team workspace, or use an invitation.',
    'auth.tabLogin': 'Sign In',
    'auth.tabRegister': 'Join with Invite',
    'auth.tabSetup': 'New workspace',
    'auth.email': 'Email',
    'auth.password': 'Password',
    'auth.signInBtn': 'Sign In',
    'auth.inviteCode': 'Invite Code',
    'auth.displayName': 'Display Name',
    'auth.jobTitle': 'Job Title',
    'auth.registerBtn': 'Join Workspace',
    'auth.orgName': 'Organization Name',
    'auth.ownerEmail': 'Owner Email',
    'auth.setupBtn': 'Create workspace',
    'auth.totpCode': '2FA Verification or Recovery Code',
    'auth.totpPlaceholder': '6-digit authenticator or recovery code',
    'auth.totpPrompt': 'Two-factor authentication is enabled on this account. Enter your 6-digit authenticator code or a recovery code.',
    'auth.orSso': 'or',
    'auth.ssoBtn': 'Sign in with SSO',
    'totp.badge': 'Account Security · 2FA',
    'totp.title': 'Two-Factor Authentication (TOTP)',
    'totp.subtitle': 'Protect your Workdeck account with RFC 6238 authenticator codes and single-use recovery codes.',
    'totp.setupIntro': 'Generate a secret key to pair with your authenticator app, then verify a 6-digit code to activate 2FA.',
    'totp.startSetupBtn': 'Generate TOTP Secret',
    'totp.secretLabel': 'Base32 Secret Key',
    'totp.uriLabel': 'Authenticator URI (otpauth://)',
    'totp.verifyCodeLabel': 'Enter 6-digit code from authenticator',
    'totp.enableBtn': 'Enable 2FA',
    'totp.recoveryTitle': 'Save Your 8 One-Time Recovery Codes',
    'totp.copyAllBtn': 'Copy All',
    'totp.recoveryWarning': 'These codes are displayed only once. Store them in a secure password manager.',
    'totp.activeDesc': 'TOTP two-factor authentication is currently active on your account. Enter a current 6-digit authenticator code or unused recovery code to disable it.',
    'totp.disableCodeLabel': 'Current 2FA or Recovery Code',
    'totp.disableBtn': 'Disable 2FA',
    'totp.statusActive': 'Active',
    'totp.statusDisabled': 'Not Enabled',
    'enterprise.title': 'Enterprise Integrations & Ops Console',
    'enterprise.subtitle': 'Configure pluggable OpenAI-compatible LLM Copilot, Feishu/DingTalk/Workdeck webhook bots, OIDC Single Sign-On, and WAL storage maintenance.',
    'enterprise.refresh': 'Sync Ops Config',
    'llm.heading': 'Pluggable LLM Copilot',
    'llm.desc': 'Connect an OpenAI-compatible endpoint (cloud or local Ollama/vLLM) governed strictly by Cordon L0–L3 tool guardrails.',
    'llm.enabled': 'Enable LLM Copilot completions',
    'llm.providerName': 'Provider Name',
    'llm.model': 'Model',
    'llm.baseUrl': 'OpenAI-Compatible Base URL',
    'llm.apiKey': 'API Key (Write-Only)',
    'llm.apiKeyPlaceholder': 'Leave blank to keep existing or omit for local Ollama',
    'llm.apiKeyConfiguredPlaceholder': 'API key configured on server (leave blank to keep)',
    'llm.clearApiKey': 'Clear stored API key on save',
    'llm.temperature': 'Temperature (0.0–2.0)',
    'llm.maxTokens': 'Max Tokens',
    'llm.testBtn': 'Test Connection',
    'llm.saveBtn': 'Save LLM Config',
    'llm.keyConfigured': 'Key Configured',
    'llm.keyNotSet': 'No Key',
    'webhooks.heading': 'Feishu / DingTalk / Workdeck Webhook Bots',
    'webhooks.desc': 'Create incoming channel bots (Feishu, DingTalk, or Workdeck JSON) and HMAC-SHA256 signed outgoing event webhooks.',
    'webhooks.incomingTitle': 'Incoming Channel Bots',
    'webhooks.botName': 'Bot Name',
    'webhooks.targetChannel': 'Target Channel',
    'webhooks.requireHmac': 'Require HMAC-SHA256 signing secret',
    'webhooks.createInBtn': 'Create Incoming Bot',
    'webhooks.oneTimeUrl': 'One-Time Invoke URL (shown once)',
    'webhooks.oneTimeSecret': 'HMAC-SHA256 Signing Secret (shown once)',
    'webhooks.curlSnippet': 'Feishu / DingTalk / Workdeck cURL Example',
    'webhooks.outgoingTitle': 'Outgoing Signed Event Webhooks',
    'webhooks.subName': 'Subscription Name',
    'webhooks.destUrl': 'Destination HTTPS URL',
    'webhooks.eventsCsv': 'Subscribed Events (comma-separated)',
    'webhooks.eventsHint': 'Supported: message.posted, task.created, task.updated, approval.submitted, approval.decided, calendar.event_created, consent.resolved, or *.',
    'webhooks.createOutBtn': 'Create Outgoing Webhook',
    'webhooks.outSecretTitle': 'Outgoing HMAC-SHA256 Secret (shown once)',
    'webhooks.revokeBtn': 'Revoke',
    'webhooks.testPingBtn': 'Test Ping',
    'webhooks.emptyIn': 'No incoming webhook bots configured yet.',
    'webhooks.emptyOut': 'No outgoing webhook subscriptions configured yet.',
    'sso.heading': 'Enterprise OIDC Single Sign-On',
    'sso.desc': 'Authenticate workspace members via OIDC Authorization Code + PKCE (S256) with IdP group-to-admin mapping.',
    'sso.enabled': 'Enable OIDC Single Sign-On',
    'sso.displayName': 'Provider Display Name',
    'sso.clientId': 'OAuth 2.0 Client ID',
    'sso.issuerUrl': 'Issuer URL',
    'sso.authEndpoint': 'Authorization Endpoint',
    'sso.tokenEndpoint': 'Token Endpoint',
    'sso.userinfoEndpoint': 'UserInfo Endpoint',
    'sso.clientSecret': 'Client Secret (Write-Only)',
    'sso.clientSecretPlaceholder': 'Leave blank to keep existing or omit for public PKCE',
    'sso.clientSecretConfiguredPlaceholder': 'Client secret configured on server (leave blank to keep)',
    'sso.clearSecret': 'Clear stored client secret on save',
    'sso.defaultRole': 'Default Role',
    'sso.adminGroups': 'Admin Groups (CSV)',
    'sso.autoProvision': 'Auto-provision new users on first SSO sign-in',
    'sso.saveBtn': 'Save SSO Config',
    'sso.secretConfigured': 'Secret Configured',
    'sso.secretNotSet': 'No Secret',
    'storage.heading': 'Storage Maintenance & Verified Restore',
    'storage.desc': 'Inspect snapshot and WAL journal footprint, compact append-only journals, or restore a SHA-256 verified JSON backup.',
    'storage.modeLabel': 'Storage Mode',
    'storage.snapshotLabel': 'Snapshot Size',
    'storage.journalBytesLabel': 'WAL Journal Size',
    'storage.journalEntriesLabel': 'WAL Journal Entries',
    'storage.compactBtn': 'Compact WAL',
    'storage.exportBtn': 'Export Verified Backup',
    'storage.restoreBtn': 'Restore Verified Backup (.json)',
    'storage.modePersistent': 'Persistent (Snapshot + WAL)',
    'storage.modeInMemory': 'In-Memory / Demo',
    'adminAudit.heading': 'Security Audit Chain & OpenAPI 3.1',
    'adminAudit.desc': 'Verify Cordon SHA-256 hash chain integrity and detached anti-rollback authority anchors, export NDJSON logs, or inspect the OpenAPI 3.1 specification.',
    'adminAudit.unverified': 'Not Verified',
    'adminAudit.cordonStatus': 'Cordon SHA-256 Chain',
    'adminAudit.cordonHead': 'Chain Head Hash',
    'adminAudit.anchorStatus': 'Authority Anchor',
    'adminAudit.anchorStats': 'Anchor Scopes & Records',
    'adminAudit.verifiedAt': 'Last Verified',
    'adminAudit.verifyBtn': 'Verify Audit Chain',
    'adminAudit.exportBtn': 'Export Audit NDJSON',
    'shortcuts.badge': 'Keyboard Navigation',
    'shortcuts.title': 'Keyboard Shortcuts',
    'shortcuts.subtitle': 'Navigate Workdeck faster with keyboard shortcuts across workspace views and native dialogs.',
    'shortcuts.globalSearch': 'Open Global Bilingual Search',
    'shortcuts.dailyAssistant': 'Jump to Today & focus oMLX Assistant',
    'shortcuts.openShortcuts': 'Show Keyboard Shortcuts',
    'shortcuts.closeDialog': 'Close active dialog or navigation drawer',
    'shortcuts.sendMessage': 'Send message, thread reply, or Copilot prompt',
    'shortcuts.moveFocus': 'Move focus across controls and landmark regions',
    'restore.badge': 'Destructive Admin Operation',
    'restore.title': 'Restore Verified Workspace Backup?',
    'restore.summary': 'This replaces the entire live workspace state with the verified JSON snapshot and notifies all connected users.',
    'restore.fileLabel': 'Backup File',
    'restore.exportedAtLabel': 'Exported At',
    'restore.shaLabel': 'SHA-256 Digest',
    'restore.sizeLabel': 'Snapshot Size',
    'restore.confirmBtn': 'Restore Workspace',
    'provision.badge': 'Android MDM · Provisioning',
    'provision.title': 'Provision Conference Panel (JSON / ADB)',
    'provision.subtitle': 'Generate a signed-trust workdeck-panel-provision-v1 bundle and Device Owner ADB bootstrap command for an Android conference panel.',
    'provision.panelId': 'Panel ID',
    'provision.roomName': 'Room Name',
    'provision.serverUrl': 'Server URL',
    'provision.otaChannel': 'OTA Channel',
    'provision.allowLocalWs': 'Allow Local Dev ws:// (loopback / local dev network only)',
    'provision.generateBtn': 'Generate Provisioning Bundle',
    'provision.jsonLabel': 'workdeck-panel-provision-v1 JSON',
    'provision.copyJsonBtn': 'Copy JSON',
    'provision.adbLabel': 'Device Owner ADB Bootstrap Command',
    'provision.copyAdbBtn': 'Copy ADB',
    'search.title': 'Quick Workspace Search',
    'search.subtitle': 'Search across messages, documents, Kanban tasks, meetings, people, and Android conference panels.',
    'search.inputLabel': 'Search query',
    'search.inputPlaceholder': 'Type keywords in English or 中文 (e.g., 投屏, panel-room-301, roadmap)...',
    'search.emptyPrompt': 'Start typing to search messages, docs, tasks, meetings, people, and panels.',
    'search.noHits': 'No matching workspace items found.',
    'consent.badge': 'L2 Human Consent · Ed25519 HITL',
    'consent.title': 'Authorize Sensitive Panel Action',
    'consent.summary': 'Review the authoritative server-pinned parameters before minting a single-use Ed25519 consent ticket.',
    'consent.action': 'Action',
    'consent.requestId': 'Request ID',
    'consent.principal': 'Principal',
    'consent.expiresAt': 'Expires At',
    'consent.digest': 'Params SHA-256 Digest',
    'consent.paramsLabel': 'Server-Pinned Parameters (Read-Only)',
    'consent.footnote': 'Signing keys never leave the Rust server. Pressing Esc dismisses this dialog without approving.',
    'consent.rejectBtn': 'Reject / Cancel',
    'consent.approveBtn': 'Approve & Sign Ed25519 Ticket',
    'auth.tabReset': 'Forgot Password',
    'auth.emailVerifyCode': '6-Digit Email Verification Code',
    'auth.sendVerifyCodeBtn': 'Send Verification Code',
    'auth.requestResetBtn': 'Request Reset Code',
    'auth.resetCode': '6-Digit Reset Code',
    'auth.newPassword': 'New Password (min 8 chars)',
    'auth.resetPasswordBtn': 'Reset Password',
    'account.changePasswordTitle': 'Change Password',
    'account.currentPassword': 'Current Password',
    'account.newPassword': 'New Password (min 8 chars)',
    'account.changePasswordBtn': 'Update Password',
    'calendar.sendInvites': 'Send .ics Email Invites',
    'calendar.downloadIcs': 'Download .ics',
    'copilot.chipAuditDns': 'Audit example.com DNS',
    'copilot.chipFixDns': 'Auto-Fix example.com Mail DNS (L2)',
    'mail.title': 'Enterprise Mail',
    'mail.subtitle': 'Internal & SMTP enterprise webmail with drafts, attachments, calendar .ics invites, Mail-to-Task, and Channel forwarding.',
    'mail.composeBtn': '+ Compose',
    'mail.searchLabel': 'Search mailbox',
    'mail.searchPlaceholder': 'Search subject, sender, body...',
    'mail.folderInbox': 'Inbox',
    'mail.folderSent': 'Sent',
    'mail.folderDrafts': 'Drafts',
    'mail.folderStarred': 'Starred',
    'mail.folderArchive': 'Archive',
    'mail.folderTrash': 'Trash',
    'mail.selectMessage': 'Select an email to read, reply, convert into a Kanban task, or forward into a team channel.',
    'mail.emptyFolder': 'No emails in this folder.',
    'mail.icsBadge': 'Calendar .ics',
    'mail.headerFrom': 'From',
    'mail.headerTo': 'To',
    'mail.headerCc': 'Cc',
    'mail.headerDate': 'Date',
    'mail.headerStatus': 'Delivery',
    'mail.replyBtn': 'Reply',
    'mail.editDraftBtn': 'Edit Draft',
    'mail.starBtn': 'Star',
    'mail.unstarBtn': 'Unstar',
    'mail.markUnreadBtn': 'Mark Unread',
    'mail.markReadBtn': 'Mark Read',
    'mail.archiveBtn': 'Archive',
    'mail.toTaskBtn': '✅ Convert to Kanban Task',
    'mail.toOmlxBtn': '✨ Ask Agent',
    'mail.forwardChannelLabel': 'Target channel',
    'mail.forwardChannelBtn': '💬 Forward to Channel',
    'mail.icsAttachmentTitle': 'Calendar Invitation (.ics)',
    'mail.attachmentsTitle': 'Attachments',
    'mail.composeBadge': 'Enterprise Mail',
    'mail.composeTitle': 'Compose Email',
    'mail.composeSubtitle': 'Deliver instantaneously to workspace colleagues or relay externally via configured SMTP/Mox transport.',
    'mail.composeTo': 'To (comma-separated emails)',
    'mail.composeCc': 'Cc (optional)',
    'mail.composeBcc': 'Bcc (optional)',
    'mail.composeSubject': 'Subject',
    'mail.subjectPlaceholder': 'Q2 Release & Domain DNS Readiness',
    'mail.composeBody': 'Message',
    'mail.bodyPlaceholder': 'Write your message...',
    'mail.saveDraftBtn': 'Save Draft',
    'mail.sendMailBtn': 'Send Mail',
    'drive.title': 'Team Drive',
    'drive.subtitle': 'Company, department, and personal file folders backed by streaming 64 MiB SHA-256 content-addressed storage.',
    'drive.uploadBtn': 'Upload to Drive',
    'drive.folders': 'Folders',
    'drive.newFolderBtn': '+ New Folder',
    'drive.folderName': 'Folder Name',
    'drive.folderScope': 'Scope',
    'drive.scopeCompany': 'Company',
    'drive.scopeDepartment': 'Department',
    'drive.scopePersonal': 'Personal',
    'drive.allFiles': 'All Drive Files',
    'drive.searchLabel': 'Filter Drive files',
    'drive.searchPlaceholder': 'Filter by filename or description...',
    'drive.uploadDescLabel': 'Upload note',
    'drive.uploadDescPlaceholder': 'Optional description for next file upload...',
    'drive.tableCaption': 'Shared Team Drive files',
    'drive.colFile': 'File',
    'drive.colSize': 'Size',
    'drive.colUploader': 'Uploader',
    'drive.colSha': 'SHA-256',
    'drive.colFolder': 'Move Folder',
    'drive.colActions': 'Actions',
    'drive.emptyFiles': 'No files in this Drive folder yet. Upload a file above.',
    'drive.downloadBtn': 'Download',
    'infra.title': 'Servers & Domains Ops',
    'infra.subtitle': 'Configure enterprise mail servers, self-registration policies, managed domains with pure-Rust DNS/DKIM auditing, managed servers, and Cordon L0–L3 autonomous infra SOPs.',
    'infra.operatorNote': 'Operator read/probe mode: DNS audits, server health probes, and Waybook SOP triggers are enabled. Mail server, registration policy, and mutation settings require Admin or Owner role.',
    'infra.mailHeading': 'Enterprise Mail Server (SMTP / IMAP / Mox)',
    'infra.mailDesc': 'Configure outbound SMTP relay or co-managed Mox mail transport with live connectivity verification.',
    'infra.mailMode': 'Transport Mode',
    'infra.mailModeInternal': 'Internal Only',
    'infra.mailModeSmtp': 'External SMTP Relay',
    'infra.mailModeMox': 'Managed Mox Server',
    'infra.primaryDomain': 'Primary Domain',
    'infra.fromAddress': 'From Address',
    'infra.fromName': 'From Display Name',
    'infra.smtpHost': 'SMTP Host',
    'infra.smtpPort': 'SMTP Port',
    'infra.smtpTls': 'SMTP TLS',
    'infra.smtpUser': 'SMTP Username',
    'infra.smtpPassword': 'SMTP Password (Write-Only)',
    'infra.smtpPassPlaceholder': 'Leave blank to keep stored secret',
    'infra.clearSmtpPass': 'Clear stored SMTP password on save',
    'infra.imapHost': 'IMAP Host (Optional)',
    'infra.imapPort': 'IMAP Port',
    'infra.imapTls': 'IMAP TLS',
    'infra.testRecipient': 'Test Recipient Email (Optional)',
    'infra.testSmtpBtn': 'Test SMTP Connection',
    'infra.saveMailBtn': 'Save Mail Server',
    'infra.regHeading': 'Account Registration Policy',
    'infra.regDesc': 'Control whether new teammates join strictly by invite code, corporate email domain allowlist, or open self-registration.',
    'infra.regMode': 'Registration Mode',
    'infra.regInviteOnly': 'Invite Only (Strictest)',
    'infra.regDomainAllowlist': 'Domain Allowlist',
    'infra.regOpen': 'Open Registration',
    'infra.allowedDomains': 'Allowed Email Domains (CSV)',
    'infra.allowedDomainsHint': 'Used when mode is Domain Allowlist (comma-separated lowercase domains).',
    'infra.requireEmailVerify': 'Require 6-digit email verification code for self-registration',
    'infra.defaultRole': 'Default Role for Self-Registered Users',
    'infra.saveRegBtn': 'Save Registration Policy',
    'infra.domainsHeading': 'Managed Domains & Autonomous DNS / DKIM Agent',
    'infra.domainsDesc': 'Audit Web, MX, SPF, DKIM, and DMARC health (L0), reconcile DNS records or rotate DKIM behind Ed25519 approval (L2), and verify L3 zone-delete hard-deny.',
    'infra.domName': 'Domain',
    'infra.domIp': 'Primary Host IP',
    'infra.domProvider': 'DNS Provider',
    'infra.domZoneId': 'Zone ID (Optional)',
    'infra.domApiEndpoint': 'API Endpoint (Optional)',
    'infra.domApiToken': 'API Token (Write-Only)',
    'infra.tokenPlaceholder': 'Leave blank to keep existing',
    'infra.domMailEnabled': 'Mail Enabled (MX/SPF/DKIM/DMARC)',
    'infra.domAutoTls': 'Auto-TLS (ACME)',
    'infra.saveDomainBtn': 'Add / Update Domain',
    'infra.auditDnsBtn': '🔍 Audit DNS (L0)',
    'infra.autoFixDnsBtn': '🤖 Agent Auto-Fix DNS (L2)',
    'infra.rotateDkimBtn': '🔑 Rotate DKIM (L2)',
    'infra.testL3ZoneBtn': '🚫 Test L3 Zone Delete Guard',
    'infra.sopsHeading': 'Autonomous Waybook Infra SOP Triggers',
    'infra.sopsDesc': 'Launch auditable multi-step infrastructure procedures paused at explicit human_gate approvals.',
    'infra.sopTargetDomain': 'Target Domain',
    'infra.runSetupSopBtn': 'Run infra-domain-mail-setup SOP',
    'infra.runDkimSopBtn': 'Run infra-mail-dkim-rotation SOP',
    'infra.openSopGatesBtn': 'Review Suspended Human Gate',
    'infra.serversHeading': 'Managed Servers & Service Operations',
    'infra.serversDesc': 'Monitor web proxy, mail, TURN relay, and database hosts with live health probes and L2-gated service restarts.',
    'infra.srvName': 'Server Name',
    'infra.srvRole': 'Role',
    'infra.srvHost': 'Host / IP',
    'infra.srvPort': 'Port',
    'infra.srvHealthUrl': 'Health URL (Optional)',
    'infra.srvHookUrl': 'Agent Hook URL (Optional)',
    'infra.srvHookSecret': 'Hook Secret (Write-Only)',
    'infra.srvNotes': 'Notes',
    'infra.srvTls': 'TLS Enabled',
    'infra.saveServerBtn': 'Add / Update Server',
    'infra.probeBtn': '⚡ Live Probe',
    'infra.restartServiceBtn': '🔄 Agent Restart Service (L2)',
    'infra.editBtn': 'Edit',
  },
  zh: {
    skipToMain: '跳转到主工作区',
    brandTagline: 'Agent-Native 协同办公套件',
    'nav.today': '今天',
    'auth.personal': '个人空间，打开后进入「今天」',
    'nav.messenger': '消息',
    'nav.mail': '企业邮箱',
    'nav.docs': '文档与知识库',
    'nav.drive': '团队云盘',
    'nav.tasks': '任务看板',
    'nav.approvals': '审批中心',
    'nav.calendar': '日历与会议',
    'nav.panels': '会议大屏与投屏',
    'nav.copilot': 'AI 助手与 SOP',
    'nav.infra': '服务器与域名运维',
    'nav.directory': '通讯录与管理',
    'nav.settings': '设置',
    'settings.title': '设置中心',
    'settings.subtitle': '管理个人工作台偏好、AI 模型与 API 接入、公司默认设置及安全治理状态。',
    'kpi.panelsOnline': '在线会议屏',
    'kpi.pendingApprovals': '待处理审批',
    'kpi.sopGates': 'SOP 人工门控',
    'kpi.auditChain': '审计哈希链',
    'topbar.searchPlaceholder': '全局搜索消息、邮件、文档、云盘、任务、会议与大屏...',
    'topbar.switchPersona': '切换演示身份',
    'topbar.signOut': '退出登录',
    'topbar.signIn': '登录',
    'topbar.menuOpen': '打开工作区导航',
    'topbar.menuClose': '关闭工作区导航',
    'topbar.notifyOn': '通知已开',
    'topbar.notifyOff': '桌面通知',
    'topbar.notifyTooltip': '切换后台消息与 L2 签批的浏览器桌面通知',
    'topbar.totpBtn': '两步验证',
    'topbar.totpActive': '两步验证 ✓',
    'topbar.shortcutsTitle': '快捷键说明 (?)',
    'status.connecting': '连接中...',
    'status.demoMode': '演示模式',
    'status.persistentMode': '持久化模式',
    'status.unreachable': '服务器不可达',
    'status.onlineSuffix': '人在线',
    'status.offlineBanner': '离线模式 — 当前展示已缓存的 Workdeck 界面外壳，恢复网络连接后将自动同步。',
    'status.backOnline': '网络连接已恢复。',
    'theme.auto': '自动',
    'theme.light': '浅色',
    'theme.dark': '深色',
    'common.refresh': '刷新',
    'common.create': '创建',
    'common.save': '保存',
    'common.cancel': '取消',
    'common.close': '关闭',
    'common.send': '发送',
    'common.delete': '删除',
    'common.all': '全部',
    'common.copy': '复制',
    'common.copied': '已复制',
    'notify.enabled': '已开启后台消息与 L2 签批浏览器通知。',
    'notify.disabled': '已关闭浏览器桌面通知。',
    'notify.blocked': '浏览器通知权限已被站点设置拦截。',
    'notify.unsupported': '当前浏览器不支持桌面通知。',
    'messenger.title': '团队消息',
    'messenger.subtitle': '实时群组频道、私信、话题回复抽屉、表情回应、安全文件附件与交互式 Workgraph 卡片。',
    'messenger.sync': '同步消息',
    'messenger.channels': '群组频道',
    'messenger.newChannelBtn': '+ 新建频道',
    'messenger.channelName': '频道名称',
    'messenger.channelTopic': '频道主题',
    'messenger.channelVisibility': '可见范围',
    'messenger.public': '公开频道',
    'messenger.private': '私密频道',
    'messenger.directMessages': '私信会话',
    'messenger.startDmBtn': '+ 发起私信',
    'messenger.pickMember': '选择成员',
    'messenger.openDm': '开始私聊',
    'messenger.onlineNow': '在线成员',
    'messenger.messageLabel': '消息内容',
    'messenger.composerPlaceholder': '输入消息，@提及同事，或引用 workgraph:// 实体...',
    'messenger.attachFile': '上传附件',
    'messenger.sendBtn': '发送消息',
    'messenger.sendShortcutHint': '⌘/Ctrl + Enter 快捷发送',
    'messenger.editChannelBtn': '编辑主题',
    'messenger.channelUpdated': '频道信息已更新。',
    'messenger.threadTitle': '话题回复',
    'messenger.replyPlaceholder': '回复此话题...',
    'messenger.replyBtn': '回复',
    'messenger.emptyChannel': '当前频道暂无消息，在下方发送第一条消息吧。',
    'messenger.deletedMsg': '[消息已撤回]',
    'messenger.repliesLabel': '条回复',
    'messenger.replyAction': '回复',
    'messenger.typing': '正在输入...',
    'messenger.loadOlder': '加载更早消息',
    'messenger.loadingOlder': '正在加载更早消息...',
    'messenger.uploadTooLarge': '附件大小超过 64 MiB 流式上传上限。',
    'docs.title': '协同文档与知识库',
    'docs.subtitle': '双态 Workgraph 文档，支持原子块级补丁、历史版本快照、文档评论与双向实体反向链接。',
    'docs.reload': '重载文档',
    'docs.spaces': '知识库空间',
    'docs.newSpaceBtn': '+ 新建空间',
    'docs.spaceName': '空间名称',
    'docs.spaceDesc': '空间说明',
    'docs.documents': '文档列表',
    'docs.importTitle': '导入 / 新建 Markdown',
    'docs.docIdLabel': '文档实体 ID',
    'docs.docIdHint': '小写字母、数字、连字符、下划线或点号。',
    'docs.markdownLabel': 'Markdown 正文',
    'docs.importBtn': '导入文档',
    'docs.selectDoc': '请选择文档',
    'docs.tabBlocks': '块编辑视图',
    'docs.tabMarkdown': 'Markdown 源码',
    'docs.tabHistory': '版本历史',
    'docs.tabPreview': '预览',
    'docs.tabSplit': '分屏',
    'docs.exportMdBtn': '⬇ 导出 .md',
    'notif.title': '通知中心',
    'search.hintNav': '选择',
    'search.hintOpen': '打开 / 执行',
    'search.hintClose': '关闭',
    'drive.previewBtn': '预览',
    'drive.renameFolderTitle': '重命名文件夹',
    'docs.toOmlxBtn': '✨ 交给助理',
    'docs.blockType': '块类型',
    'docs.blockHeading': '标题',
    'docs.blockParagraph': '正文段落',
    'docs.blockChecklist': '待办清单',
    'docs.blockCode': '代码块',
    'docs.blockCallout': '高亮提示',
    'docs.blockContent': '内容',
    'docs.blockPlaceholder': '通过原子 DocumentPatch 追加内容块...',
    'docs.addBlockBtn': '添加块',
    'docs.commentsTitle': '文档评论',
    'docs.commentPlaceholder': '输入评审意见或协作评论...',
    'docs.postCommentBtn': '发表评论',
    'docs.backlinksTitle': '图谱反向链接',
    'docs.refreshGraph': '刷新图谱',
    'docs.incoming': '入站引用',
    'docs.outgoing': '出站引用',
    'docs.noHistory': '暂无历史修订记录。',
    'docs.noComments': '暂无评论。',
    'tasks.title': '任务与敏捷看板',
    'tasks.subtitle': '按待办、进行中、评审中、已完成四列管理团队交付，支持 WebSocket 实时同步。',
    'tasks.newTask': '新建任务',
    'tasks.taskTitle': '任务标题',
    'tasks.titlePlaceholder': '例如：准备 Q2 安卓会议大屏 OTA 验收清单',
    'tasks.priority': '优先级',
    'tasks.assignee': '负责人',
    'tasks.unassigned': '未指派',
    'tasks.dueDate': '截止日期',
    'tasks.status': '所在列',
    'tasks.createBtn': '+ 新建任务',
    'tasks.prioLow': '低',
    'tasks.prioMedium': '中',
    'tasks.prioHigh': '高',
    'tasks.prioUrgent': '紧急',
    'tasks.colBacklog': '待办 Backlog',
    'tasks.colInProgress': '进行中',
    'tasks.colInReview': '评审中',
    'tasks.colDone': '已完成',
    'tasks.emptyCol': '暂无任务',
    'tasks.dragHint': '拖动卡片跨列流转，或使用左右按钮',
    'approvals.title': '统一审批中心',
    'approvals.subtitle': '企业多级 OA 审批（请假、报销、采购、权限）与 Cordon L2 Ed25519 技术签批统一治理。',
    'approvals.tabOa': 'OA 业务审批',
    'approvals.tabCordon': 'Cordon L2 密码学签批',
    'approvals.submitTitle': '发起 OA 审批',
    'approvals.templateLabel': '审批模板',
    'approvals.requestTitle': '申请标题',
    'approvals.titlePlaceholder': '例如：301 会议室无线投屏配件采购',
    'approvals.stage1Approver': '一级审批人',
    'approvals.stage2Approver': '二级审批人（可选）',
    'approvals.noneOptional': '无（单级审批）',
    'approvals.submitBtn': '提交审批',
    'approvals.workflowList': '审批单列表',
    'approvals.statusFilter': '状态筛选',
    'approvals.statusPending': '审批中',
    'approvals.statusApproved': '已通过',
    'approvals.statusRejected': '已驳回',
    'approvals.statusCancelled': '已撤销',
    'approvals.approveBtn': '同意',
    'approvals.rejectBtn': '驳回',
    'approvals.withdrawBtn': '撤回',
    'approvals.commentPlaceholder': '审批意见（可选）...',
    'approvals.emptyOa': '当前条件下暂无 OA 审批单。',
    'approvals.cordonHeading': '待签批 Cordon L2HumanConsent 请求',
    'approvals.cordonDesc': '敏感大屏重启、OTA 等操作需经人工审核，由 Rust 服务端签发一次性 Ed25519 票据。',
    'approvals.emptyCordon': '暂无待签批的 Cordon L2 请求。可在会议大屏或 AI 助手中触发 L2 操作进行测试。',
    'approvals.reviewSignBtn': '审核并签发 Ed25519 票据',
    'calendar.title': '日历与音视频会议',
    'calendar.subtitle': '会议室大屏冲突检测预约、参会人 RSVP 回执与内置 WebRTC 多人音视频及屏幕共享会议室。',
    'calendar.instantMeeting': '发起即时视频会议',
    'calendar.exportIcsBtn': '⬇ 导出 .ics',
    'calendar.scheduleTitle': '预约会议与会议室',
    'calendar.eventTitle': '会议主题',
    'calendar.titlePlaceholder': '周度架构评审与会议室运维同步',
    'calendar.agenda': '会议议程 / 备注',
    'calendar.agendaPlaceholder': '可选会议议程...',
    'calendar.startTime': '开始时间',
    'calendar.endTime': '结束时间',
    'calendar.roomPanel': '绑定会议室大屏（自动检测时段冲突）',
    'calendar.noRoomPanel': '仅线上会议（不占用物理会议室）',
    'calendar.attendees': '参会成员',
    'calendar.scheduleBtn': '创建会议',
    'calendar.agendaHeading': '日程与会议列表',
    'calendar.emptyAgenda': '暂无会议日程，请在左侧创建。',
    'calendar.joinVideo': '加入视频会议',
    'calendar.castToPanel': '一键投屏到会议室',
    'calendar.rsvpAccepted': '接受',
    'calendar.rsvpTentative': '待定',
    'calendar.rsvpDeclined': '谢绝',
    'calendar.rescheduleBtn': '改期',
    'calendar.saveReschedule': '保存改期',
    'calendar.rescheduled': '会议时间已更新。',
    'calendar.invalidRange': '结束时间必须晚于开始时间。',
    'meeting.copyCode': '复制会议码',
    'meeting.leave': '离开会议',
    'meeting.micOn': '麦克风已开',
    'meeting.micMuted': '麦克风已静音',
    'meeting.camOn': '摄像头已开',
    'meeting.camOff': '摄像头已关',
    'meeting.shareScreen': '共享屏幕',
    'meeting.stopShare': '停止共享',
    'meeting.raiseHand': '举手发言',
    'meeting.lowerHand': '取消举手',
    'meeting.chatTitle': '会中聊天',
    'meeting.chatPlaceholder': '发送会中消息...',
    'panels.title': '会议大屏与无线投屏',
    'panels.subtitle': '实时 Telepane 远控画面、触控与安卓按键控制、40 字节 TPVF 无线投屏、Cordon L0–L3 策略与 Weir APK OTA 校验。',
    'panels.refreshFleet': '刷新大屏列表',
    'panels.provisionBtn': '配网大屏 (JSON / ADB)',
    'panels.fleet': '大屏设备池',
    'panels.noPanelSelected': '未选择大屏',
    'panels.castCode': '投屏码',
    'panels.sessionCluster': '远控会话',
    'panels.reconnectWs': '重连 WS',
    'panels.requestConsent': '请求远控授权',
    'panels.approveDemoConsent': '演示一键授权',
    'panels.revokeSession': '撤销会话',
    'panels.castCluster': '无线投屏 (TPVF)',
    'panels.presenterName': '投屏人姓名',
    'panels.castScreen': '投送本机屏幕',
    'panels.castDemo': '投送演示幻灯片',
    'panels.prevSlide': '上一页',
    'panels.nextSlide': '下一页',
    'panels.stopCast': '停止投屏',
    'panels.textInputPlaceholder': '输入要发送到安卓大屏的文本...',
    'panels.sendText': '发送文本',
    'panels.cordonHeading': 'Cordon 策略动作 (L0–L3)',
    'panels.cordonDesc': 'L0/L1 自动执行并审计；L2 需 Ed25519 人工签批；L3 永久硬拒绝。',
    'hw.back': '返回',
    'hw.home': '主页',
    'hw.recents': '多任务',
    'hw.volDown': '音量 −',
    'hw.volUp': '音量 +',
    'hw.mute': '静音',
    'hw.wake': '唤醒',
    'hw.inputSource': '信号源',
    'hw.power': '电源',
    'ota.heading': 'Weir 安卓 APK OTA 验签器',
    'ota.desc': '严格校验 Ed25519 签名、发布通道、递增 versionCode、min_sdk 与签名证书 SHA-256 钉扎。',
    'ota.loadDemo': '加载签名示例',
    'ota.currentVer': '当前 SemVer',
    'ota.currentCode': '当前 versionCode',
    'ota.deviceSdk': '设备 API 级别',
    'ota.packageName': '预期包名',
    'ota.certPin': '钉扎签名证书 SHA-256',
    'ota.manifestJson': '签名发布清单 JSON',
    'ota.manifestPlaceholder': '点击“加载签名示例”获取服务端实时签发的 Weir 清单...',
    'ota.verifyBtn': '验证 OTA 清单',
    'ota.testDowngrade': '测试防降级拦截',
    'ota.testBadCert': '测试错误证书拦截',
    'copilot.title': 'AI 助手、活文档 SOP 与审计链',
    'copilot.subtitle': '受 Cordon L0–L3 治理的 Workdeck AI 助手、外部 MCP JSON-RPC 网关、Waybook 活 SOP 与 SHA-256 不可篡改审计链。',
    'copilot.refreshAll': '刷新 SOP 与审计',
    'copilot.chatTitle': 'Workdeck AI 助手',
    'copilot.chatDesc': '所有办公与大屏指令均经 Cordon L0–L3 权限策略执行，L2 操作自动弹出 Ed25519 人工确认。',
    'copilot.inputPlaceholder': '试试 /summary、/task ...、/diagnose panel-room-301、/restart panel-room-301 或自然语言中文指令...',
    'copilot.sendBtn': '发送指令',
    'copilot.welcome': 'Workdeck AI 助手已就绪。每条指令都受 Cordon L0–L3 安全策略约束并写入 SHA-256 审计链，点击上方快捷指令即可体验！',
    'copilot.engineDeterministic': '确定性本地引擎',
    'copilot.engineLlmPrefix': 'LLM + Cordon 护栏',
    'copilot.pillLlm': 'LLM 大模型',
    'copilot.pillDeterministic': '本地确定性',
    'copilot.pillFallback': '降级 · 本地确定性',
    'mcp.heading': '外部 MCP 网关',
    'mcp.desc': '支持外部 AI Agent 通过认证 HTTP JSON-RPC 2.0 接入 Workdeck 能力。',
    'mcp.endpointLabel': '接口地址',
    'mcp.methodsLabel': '支持方法',
    'mcp.securityLabel': '安全护栏',
    'mcp.securityDesc': '严格继承当前登录用户 RBAC 作用域与 Cordon L0–L3 审计链',
    'mcp.probeBtn': '探测 MCP tools/list',
    'mcp.copyUrl': '复制接口地址',
    'sops.catalogHeading': 'Waybook SOP 流程库',
    'sops.catalogDesc': '针对目标会议室大屏运行白名单化运维标准作业程序。',
    'sops.targetPanel': '目标大屏',
    'sops.pendingHeading': '挂起的人工门控',
    'sops.pendingDesc': '审核停留在 human_gate 的检查点，批准后继续执行。',
    'sops.traceHeading': '最新 SOP 执行轨迹',
    'sops.runBtn': '运行 SOP',
    'sops.approveResume': '批准并继续',
    'sops.rejectEscalate': '驳回并升级',
    'audit.heading': 'SHA-256 防篡改审计哈希链',
    'audit.desc': '每次 L0–L3 动作调用、签批请求、同意与拒绝均按顺序串联 SHA-256 哈希。',
    'audit.verifyBtn': '校验 SHA-256 哈希链',
    'audit.exportBtn': '导出审计日志',
    'audit.openApiLink': 'OpenAPI 3.1 规范',
    'audit.caption': 'Cordon SHA-256 哈希链审计日志',
    'audit.colSeq': '序号',
    'audit.colTime': '时间',
    'audit.colActor': '执行者',
    'audit.colAction': '动作',
    'audit.colTier': '风险等级',
    'audit.colOutcome': '结果',
    'audit.colDigest': '参数摘要',
    'audit.colHash': '哈希链值',
    'directory.title': '组织通讯录与管理',
    'directory.subtitle': '部门组织架构、成员 RBAC 角色与启停控制、限时邀请码生成与 SHA-256 校验工作区备份。',
    'directory.departments': '部门架构',
    'directory.newDeptName': '新部门名称',
    'directory.parentDept': '上级部门',
    'directory.topLevel': '顶级部门',
    'directory.addDeptBtn': '添加部门',
    'directory.backupTitle': 'SHA-256 校验备份',
    'directory.backupDesc': '一键导出完整工作区 JSON 快照及其 SHA-256 完整性校验码。',
    'directory.backupBtn': '下载 SHA-256 校验备份',
    'directory.members': '组织成员',
    'directory.rbacNote': 'RBAC 角色决定成员在办公协同与会议室大屏上的 Cordon 作用域权限。',
    'directory.invitesTitle': '团队邀请码管理',
    'directory.invitesDesc': '生成带有效期和使用次数上限的邀请码，用于新成员自助注册。',
    'directory.role': '授予角色',
    'directory.department': '所属部门',
    'directory.ttlHours': '有效期(时)',
    'directory.maxUses': '上限次数',
    'directory.createInviteBtn': '生成邀请码',
    'directory.activate': '启用',
    'directory.deactivate': '停用',
    'directory.dmBtn': '私信',
    'auth.badge': 'Workdeck 身份认证',
    'auth.title': '登录 Workdeck 工作区',
    'auth.subtitle': '登录，创建个人空间或团队，或使用邀请码加入。',
    'auth.tabLogin': '账号登录',
    'auth.tabRegister': '邀请码加入',
    'auth.tabSetup': '创建空间',
    'auth.email': '邮箱',
    'auth.password': '密码',
    'auth.signInBtn': '立即登录',
    'auth.inviteCode': '邀请码',
    'auth.displayName': '显示姓名',
    'auth.jobTitle': '职位头衔',
    'auth.registerBtn': '加入工作区',
    'auth.orgName': '组织名称',
    'auth.ownerEmail': '所有者邮箱',
    'auth.setupBtn': '创建工作空间',
    'auth.totpCode': '两步验证码或恢复码',
    'auth.totpPlaceholder': '输入 6 位动态验证码或恢复码',
    'auth.totpPrompt': '该账号已开启两步验证，请输入 6 位动态验证码或一次性恢复码。',
    'auth.orSso': '或',
    'auth.ssoBtn': '使用企业 SSO 登录',
    'totp.badge': '账号安全 · 两步验证',
    'totp.title': '两步验证 (TOTP 2FA)',
    'totp.subtitle': '使用 RFC 6238 动态口令与一次性恢复码增强 Workdeck 账号安全防护。',
    'totp.setupIntro': '生成绑定密钥并添加到身份验证器 App，随后输入 6 位验证码即可启用。',
    'totp.startSetupBtn': '生成 TOTP 密钥',
    'totp.secretLabel': 'Base32 绑定密钥',
    'totp.uriLabel': '验证器 URI (otpauth://)',
    'totp.verifyCodeLabel': '输入验证器中的 6 位动态码',
    'totp.enableBtn': '启用两步验证',
    'totp.recoveryTitle': '请妥善保存 8 个一次性恢复码',
    'totp.copyAllBtn': '复制全部',
    'totp.recoveryWarning': '恢复码仅显示这一次，请立即保存到安全密码管理器中。',
    'totp.activeDesc': '您的账号已启用 TOTP 两步验证。如需关闭，请输入当前 6 位动态码或未使用过的恢复码。',
    'totp.disableCodeLabel': '当前动态码或恢复码',
    'totp.disableBtn': '关闭两步验证',
    'totp.statusActive': '已启用',
    'totp.statusDisabled': '未启用',
    'enterprise.title': '企业集成与运维控制台',
    'enterprise.subtitle': '配置可插拔 OpenAI 兼容 LLM 助手、飞书/钉钉/Workdeck 机器人 Webhook、OIDC 单点登录与 WAL 存储维护。',
    'enterprise.refresh': '同步运维配置',
    'llm.heading': '可插拔 LLM AI 助手',
    'llm.desc': '接入云端或本地 Ollama/vLLM 的 OpenAI 兼容模型，全部工具调用仍受 Cordon L0–L3 护栏约束。',
    'llm.enabled': '启用 LLM Copilot 对话与工具调用',
    'llm.providerName': '提供商名称',
    'llm.model': '模型名称',
    'llm.baseUrl': 'OpenAI 兼容接口地址',
    'llm.apiKey': 'API 密钥（仅写入）',
    'llm.apiKeyPlaceholder': '留空则保留现有密钥，本地 Ollama 可不填',
    'llm.apiKeyConfiguredPlaceholder': '服务端已配置密钥（留空则保持不变）',
    'llm.clearApiKey': '保存时清除已存储的 API 密钥',
    'llm.temperature': '采样温度 (0.0–2.0)',
    'llm.maxTokens': '最大输出 Token',
    'llm.testBtn': '测试连通性',
    'llm.saveBtn': '保存 LLM 配置',
    'llm.keyConfigured': '已配置密钥',
    'llm.keyNotSet': '未配置密钥',
    'webhooks.heading': '飞书 / 钉钉 / Workdeck Webhook 机器人',
    'webhooks.desc': '创建群组入站机器人（原生兼容飞书、钉钉、Workdeck JSON）与 HMAC-SHA256 签名出站事件订阅。',
    'webhooks.incomingTitle': '入站群机器人',
    'webhooks.botName': '机器人名称',
    'webhooks.targetChannel': '推送频道',
    'webhooks.requireHmac': '启用 HMAC-SHA256 签名校验',
    'webhooks.createInBtn': '创建入站机器人',
    'webhooks.oneTimeUrl': '一次性调用地址（仅显示一次）',
    'webhooks.oneTimeSecret': 'HMAC-SHA256 签名密钥（仅显示一次）',
    'webhooks.curlSnippet': '飞书 / 钉钉 / Workdeck cURL 调用示例',
    'webhooks.outgoingTitle': '出站签名事件 Webhook',
    'webhooks.subName': '订阅名称',
    'webhooks.destUrl': '目标 HTTPS 接收地址',
    'webhooks.eventsCsv': '订阅事件（逗号分隔）',
    'webhooks.eventsHint': '支持事件：message.posted, task.created, task.updated, approval.submitted, approval.decided, calendar.event_created, consent.resolved 或 *。',
    'webhooks.createOutBtn': '创建出站订阅',
    'webhooks.outSecretTitle': '出站 HMAC-SHA256 签名密钥（仅显示一次）',
    'webhooks.revokeBtn': '吊销',
    'webhooks.testPingBtn': '发送测试',
    'webhooks.emptyIn': '暂未配置入站 Webhook 机器人。',
    'webhooks.emptyOut': '暂未配置出站事件 Webhook。',
    'sso.heading': '企业 OIDC 单点登录 (SSO)',
    'sso.desc': '基于 OIDC 授权码 + PKCE (S256) 实现企业统一认证，支持 IdP 分组自动映射管理员角色。',
    'sso.enabled': '启用企业 OIDC 单点登录',
    'sso.displayName': '登录按钮名称',
    'sso.clientId': 'OAuth 2.0 Client ID',
    'sso.issuerUrl': 'Issuer URL',
    'sso.authEndpoint': '授权端点 (Authorization)',
    'sso.tokenEndpoint': '令牌端点 (Token)',
    'sso.userinfoEndpoint': '用户信息端点 (UserInfo)',
    'sso.clientSecret': 'Client Secret（仅写入）',
    'sso.clientSecretPlaceholder': '留空保留现有密钥，纯 PKCE 公开客户端可不填',
    'sso.clientSecretConfiguredPlaceholder': '服务端已配置密钥（留空则保持不变）',
    'sso.clearSecret': '保存时清除已存储的 Client Secret',
    'sso.defaultRole': '默认自动分配角色',
    'sso.adminGroups': '管理员分组 (逗号分隔)',
    'sso.autoProvision': '首次 SSO 登录时自动创建目录成员',
    'sso.saveBtn': '保存 SSO 配置',
    'sso.secretConfigured': '已配置密钥',
    'sso.secretNotSet': '未配置密钥',
    'storage.heading': '存储维护与校验备份恢复',
    'storage.desc': '查看快照与 WAL 日志体积、一键压缩 WAL 日志，或恢复经 SHA-256 校验的工作区 JSON 备份。',
    'storage.modeLabel': '持久化模式',
    'storage.snapshotLabel': '快照文件大小',
    'storage.journalBytesLabel': 'WAL 日志大小',
    'storage.journalEntriesLabel': 'WAL 日志条数',
    'storage.compactBtn': '压缩 WAL 日志',
    'storage.exportBtn': '导出校验备份',
    'storage.restoreBtn': '恢复校验备份 (.json)',
    'storage.modePersistent': '磁盘持久化 (快照 + WAL)',
    'storage.modeInMemory': '内存 / 演示模式',
    'adminAudit.heading': '安全审计链与 OpenAPI 3.1 规范',
    'adminAudit.desc': '校验 Cordon SHA-256 哈希链与独立防回滚锚点完整性，导出 NDJSON 审计日志，或查阅 OpenAPI 3.1 接口规范。',
    'adminAudit.unverified': '尚未校验',
    'adminAudit.cordonStatus': 'Cordon SHA-256 链',
    'adminAudit.cordonHead': '链头哈希摘要',
    'adminAudit.anchorStatus': '独立防回滚锚点',
    'adminAudit.anchorStats': '锚点作用域与记录',
    'adminAudit.verifiedAt': '最近校验时间',
    'adminAudit.verifyBtn': '校验审计链',
    'adminAudit.exportBtn': '导出审计日志',
    'shortcuts.badge': '键盘快捷键',
    'shortcuts.title': '键盘快捷键',
    'shortcuts.subtitle': '使用键盘快捷键在工作区模块与原生弹窗间快速导航。',
    'shortcuts.globalSearch': '打开全局双语快速搜索',
    'shortcuts.dailyAssistant': '跳转到今日自用并聚焦 oMLX 助理',
    'shortcuts.openShortcuts': '打开快捷键说明窗口',
    'shortcuts.closeDialog': '关闭当前弹窗或移动端导航抽屉',
    'shortcuts.sendMessage': '发送消息、线程回复或 Copilot 指令',
    'shortcuts.moveFocus': '在界面控件与无障碍区域之间切换焦点',
    'restore.badge': '高危管理员操作',
    'restore.title': '确认恢复校验工作区备份？',
    'restore.summary': '此操作将使用该经 SHA-256 校验的 JSON 快照完整替换当前实时工作区数据，并通知所有在线成员同步刷新。',
    'restore.fileLabel': '备份文件',
    'restore.exportedAtLabel': '导出时间',
    'restore.shaLabel': 'SHA-256 校验摘要',
    'restore.sizeLabel': '快照大小',
    'restore.confirmBtn': '确认恢复工作区',
    'provision.badge': '安卓 MDM · 会议屏配网',
    'provision.title': '生成会议大屏配网包 (JSON / ADB)',
    'provision.subtitle': '生成含 OTA 信任锚点的 workdeck-panel-provision-v1 JSON 配置包与 Device Owner ADB 引导命令。',
    'provision.panelId': '大屏设备 ID',
    'provision.roomName': '会议室名称',
    'provision.serverUrl': '服务端地址',
    'provision.otaChannel': 'OTA 通道',
    'provision.allowLocalWs': '允许本地开发 ws://（仅限回环或局域网开发环境）',
    'provision.generateBtn': '生成配网包',
    'provision.jsonLabel': 'workdeck-panel-provision-v1 JSON 配置',
    'provision.copyJsonBtn': '复制 JSON',
    'provision.adbLabel': 'Device Owner ADB 引导命令',
    'provision.copyAdbBtn': '复制 ADB 命令',
    'search.title': '全局双语快速搜索',
    'search.subtitle': '一键检索消息、文档、任务看板、会议日程、组织成员与安卓会议大屏。',
    'search.inputLabel': '搜索关键词',
    'search.inputPlaceholder': '输入中文或英文关键词（如：投屏、panel-room-301、roadmap）...',
    'search.emptyPrompt': '输入关键词以搜索消息、文档、任务、会议、成员和大屏。',
    'search.noHits': '未找到匹配的工作区内容。',
    'consent.badge': 'L2 人工确认 · Ed25519 HITL',
    'consent.title': '审批敏感大屏操作',
    'consent.summary': '请核对服务端锁定的权威参数，确认后由 Rust 服务端签发一次性 Ed25519 授权票据。',
    'consent.action': '操作动作',
    'consent.requestId': '请求编号',
    'consent.principal': '操作主体',
    'consent.expiresAt': '过期时间',
    'consent.digest': '参数 SHA-256 摘要',
    'consent.paramsLabel': '服务端锁定参数（只读）',
    'consent.footnote': '签名私钥永不离开 Rust 服务端。按 Esc 键将直接关闭窗口且不批准该请求。',
    'consent.rejectBtn': '拒绝 / 取消',
    'consent.approveBtn': '批准并签发 Ed25519 票据',
    'auth.tabReset': '忘记密码',
    'auth.emailVerifyCode': '6 位邮箱验证码',
    'auth.sendVerifyCodeBtn': '发送验证码',
    'auth.requestResetBtn': '发送重置码',
    'auth.resetCode': '6 位密码重置码',
    'auth.newPassword': '新密码（至少 8 位）',
    'auth.resetPasswordBtn': '重置密码',
    'account.changePasswordTitle': '修改登录密码',
    'account.currentPassword': '当前密码',
    'account.newPassword': '新密码（至少 8 位）',
    'account.changePasswordBtn': '更新密码',
    'calendar.sendInvites': '发送 .ics 日历邮件邀请',
    'calendar.downloadIcs': '下载 .ics',
    'copilot.chipAuditDns': '检查 example.com 域名 DNS',
    'copilot.chipFixDns': '自动修复 example.com 邮件域名解析',
    'mail.title': '企业邮箱',
    'mail.subtitle': '支持内部直投、SMTP 外发与托管 Mox 的企业级 Webmail，内置草稿、附件、.ics 日历邀请、邮件转任务与转发到频道。',
    'mail.composeBtn': '+ 写邮件',
    'mail.searchLabel': '搜索邮箱',
    'mail.searchPlaceholder': '搜索主题、发件人或正文...',
    'mail.folderInbox': '收件箱',
    'mail.folderSent': '已发送',
    'mail.folderDrafts': '草稿箱',
    'mail.folderStarred': '星标邮件',
    'mail.folderArchive': '归档',
    'mail.folderTrash': '废纸篓',
    'mail.selectMessage': '选择一封邮件进行阅读、回复、一键转为看板任务或转发至团队频道。',
    'mail.emptyFolder': '当前文件夹暂无邮件。',
    'mail.icsBadge': '日历 .ics',
    'mail.headerFrom': '发件人',
    'mail.headerTo': '收件人',
    'mail.headerCc': '抄送',
    'mail.headerDate': '时间',
    'mail.headerStatus': '投递状态',
    'mail.replyBtn': '回复',
    'mail.editDraftBtn': '继续编辑草稿',
    'mail.starBtn': '标星',
    'mail.unstarBtn': '取消星标',
    'mail.markUnreadBtn': '标为未读',
    'mail.markReadBtn': '标为已读',
    'mail.archiveBtn': '归档',
    'mail.toTaskBtn': '✅ 转为看板任务',
    'mail.toOmlxBtn': '✨ 交给助理',
    'mail.forwardChannelLabel': '目标频道',
    'mail.forwardChannelBtn': '💬 转发到频道',
    'mail.icsAttachmentTitle': '日历邀请附件 (.ics)',
    'mail.attachmentsTitle': '邮件附件',
    'mail.composeBadge': '企业邮箱',
    'mail.composeTitle': '撰写邮件',
    'mail.composeSubtitle': '同组织成员实时站内投递，外部邮箱将自动通过已配置的 SMTP / Mox 中继发出。',
    'mail.composeTo': '收件人（多个邮箱请用英文逗号分隔）',
    'mail.composeCc': '抄送 Cc（可选）',
    'mail.composeBcc': '密送 Bcc（可选）',
    'mail.composeSubject': '邮件主题',
    'mail.subjectPlaceholder': 'Q2 版本发布与域名 DNS 健康巡检',
    'mail.composeBody': '邮件正文',
    'mail.bodyPlaceholder': '请输入邮件内容...',
    'mail.saveDraftBtn': '存草稿',
    'mail.sendMailBtn': '发送邮件',
    'drive.title': '团队云盘',
    'drive.subtitle': '支持公司、部门与个人三级目录权限，底层基于 64 MiB 流式 SHA-256 内容寻址存储。',
    'drive.uploadBtn': '上传到云盘',
    'drive.folders': '云盘目录',
    'drive.newFolderBtn': '+ 新建文件夹',
    'drive.folderName': '文件夹名称',
    'drive.folderScope': '可见范围',
    'drive.scopeCompany': '公司共享',
    'drive.scopeDepartment': '部门共享',
    'drive.scopePersonal': '个人私密',
    'drive.allFiles': '全部云盘文件',
    'drive.searchLabel': '筛选云盘文件',
    'drive.searchPlaceholder': '按文件名或备注筛选...',
    'drive.uploadDescLabel': '上传文件说明',
    'drive.uploadDescPlaceholder': '为下次上传的文件添加可选说明...',
    'drive.tableCaption': '团队云盘文件列表',
    'drive.colFile': '文件',
    'drive.colSize': '大小',
    'drive.colUploader': '上传者',
    'drive.colSha': 'SHA-256',
    'drive.colFolder': '移动目录',
    'drive.colActions': '操作',
    'drive.emptyFiles': '当前目录下暂无文件，请点击上方按钮上传。',
    'drive.downloadBtn': '下载',
    'infra.title': '服务器与域名运维',
    'infra.subtitle': '内置企业邮件服务器配置、账号注册策略、纯 Rust 域名 DNS/DKIM 健康审计、主机节点巡检与 Cordon L0–L3 Agent 自动运维 SOP。',
    'infra.operatorNote': '当前为运维人员（Operator）视图：可执行 DNS 审计、服务器探针与 Waybook SOP；邮件服务器、注册策略及增删配置需管理员或所有者权限。',
    'infra.mailHeading': '企业邮件服务器（SMTP / IMAP / Mox）',
    'infra.mailDesc': '配置外部 SMTP 中继或自托管 Mox 邮件服务，并实时测试握手连通性与发信统计。',
    'infra.mailMode': '传输模式',
    'infra.mailModeInternal': '仅站内邮件',
    'infra.mailModeSmtp': '外部 SMTP 中继',
    'infra.mailModeMox': '托管 Mox 邮件服务器',
    'infra.primaryDomain': '主邮件域名',
    'infra.fromAddress': '默认发件地址',
    'infra.fromName': '默认发件人名称',
    'infra.smtpHost': 'SMTP 主机',
    'infra.smtpPort': 'SMTP 端口',
    'infra.smtpTls': 'SMTP 加密模式',
    'infra.smtpUser': 'SMTP 用户名',
    'infra.smtpPassword': 'SMTP 密码（只写）',
    'infra.smtpPassPlaceholder': '留空保持已存密钥不变',
    'infra.clearSmtpPass': '保存时清除已存储的 SMTP 密码',
    'infra.imapHost': 'IMAP 主机（可选）',
    'infra.imapPort': 'IMAP 端口',
    'infra.imapTls': '启用 IMAP TLS',
    'infra.testRecipient': '测试收件人邮箱（可选）',
    'infra.testSmtpBtn': '测试 SMTP 连通性',
    'infra.saveMailBtn': '保存邮件服务器配置',
    'infra.regHeading': '账号注册策略',
    'infra.regDesc': '控制新成员通过邀请码、企业邮箱域名白名单或开放自助注册加入工作区。',
    'infra.regMode': '注册模式',
    'infra.regInviteOnly': '仅邀请码（最严格）',
    'infra.regDomainAllowlist': '企业域名白名单',
    'infra.regOpen': '开放自助注册',
    'infra.allowedDomains': '允许的企业邮箱域名（逗号分隔）',
    'infra.allowedDomainsHint': '在“企业域名白名单”模式下生效（小写域名，英文逗号分隔）。',
    'infra.requireEmailVerify': '自助注册时要求 6 位邮箱验证码校验',
    'infra.defaultRole': '自助注册用户的默认 RBAC 角色',
    'infra.saveRegBtn': '保存注册策略',
    'infra.domainsHeading': '托管域名与自主 DNS / DKIM 运维 Agent',
    'infra.domainsDesc': '支持 Web/MX/SPF/DKIM/DMARC 只读体检（L0）、Ed25519 人工签批后自动修复 DNS 或轮换 DKIM（L2），以及 L3 删区硬拒绝护栏验证。',
    'infra.domName': '域名',
    'infra.domIp': '主服务器 IP',
    'infra.domProvider': 'DNS 服务商',
    'infra.domZoneId': 'Zone ID（可选）',
    'infra.domApiEndpoint': 'API 地址（可选）',
    'infra.domApiToken': 'API Token（只写）',
    'infra.tokenPlaceholder': '留空保持已存密钥不变',
    'infra.domMailEnabled': '启用企业邮箱解析（MX/SPF/DKIM/DMARC）',
    'infra.domAutoTls': '启用自动 TLS（ACME）',
    'infra.saveDomainBtn': '添加 / 更新域名',
    'infra.auditDnsBtn': '🔍 体检 DNS (L0)',
    'infra.autoFixDnsBtn': '🤖 Agent 自动修复 DNS (L2)',
    'infra.rotateDkimBtn': '🔑 轮换 DKIM 密钥 (L2)',
    'infra.testL3ZoneBtn': '🚫 测试 L3 删区硬拒绝',
    'infra.sopsHeading': 'Waybook 基础设施自动运维 SOP',
    'infra.sopsDesc': '一键触发多步骤基础设施标准作业程序，在关键变更节点挂起等待人工审批。',
    'infra.sopTargetDomain': '目标域名',
    'infra.runSetupSopBtn': '运行 infra-domain-mail-setup SOP',
    'infra.runDkimSopBtn': '运行 infra-mail-dkim-rotation SOP',
    'infra.openSopGatesBtn': '前往审批挂起的 SOP 门控',
    'infra.serversHeading': '托管服务器与服务运维',
    'infra.serversDesc': '管理反向代理、邮件服务器、TURN 中继与数据库节点，支持实时探活与 L2 签批重启服务。',
    'infra.srvName': '服务器名称',
    'infra.srvRole': '节点角色',
    'infra.srvHost': '主机 / IP',
    'infra.srvPort': '端口',
    'infra.srvHealthUrl': '健康检查 URL（可选）',
    'infra.srvHookUrl': 'Agent 运维 Hook URL（可选）',
    'infra.srvHookSecret': 'Hook 密钥（只写）',
    'infra.srvNotes': '运维备注',
    'infra.srvTls': '启用 TLS',
    'infra.saveServerBtn': '添加 / 更新服务器',
    'infra.probeBtn': '⚡ 实时探活',
    'infra.restartServiceBtn': '🔄 Agent 重启服务 (L2)',
    'infra.editBtn': '编辑',
  },
};

// ============================================================================
// TPVF Binary Video Frame Codec
// ============================================================================

function encodeTpvfFrame({
  codec = TPVF_CODEC_JPEG,
  rotation = 0,
  keyframe = true,
  displayId = 0,
  sequence = 0n,
  timestampUs = 0n,
  width,
  height,
  payloadBytes,
}) {
  if (!payloadBytes || payloadBytes.byteLength === 0) {
    throw new Error('TPVF payload must not be empty');
  }
  if (payloadBytes.byteLength > TPVF_MAX_PAYLOAD_BYTES) {
    throw new Error(`TPVF payload exceeds ${TPVF_MAX_PAYLOAD_BYTES} bytes`);
  }
  if (width < 1 || width > TPVF_MAX_DIMENSION_PX || height < 1 || height > TPVF_MAX_DIMENSION_PX) {
    throw new Error(`Invalid TPVF frame dimensions: ${width}x${height}`);
  }

  const buffer = new ArrayBuffer(TPVF_HEADER_BYTES + payloadBytes.byteLength);
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);

  bytes.set(TPVF_MAGIC, 0);
  view.setUint8(4, TPVF_VERSION);
  view.setUint8(5, codec);
  view.setUint8(6, rotation);
  view.setUint8(7, keyframe ? 1 : 0);
  view.setUint32(8, displayId >>> 0, false);
  view.setBigUint64(12, BigInt(sequence), false);
  view.setBigUint64(20, BigInt(timestampUs), false);
  view.setUint32(28, width >>> 0, false);
  view.setUint32(32, height >>> 0, false);
  view.setUint32(36, payloadBytes.byteLength >>> 0, false);
  bytes.set(payloadBytes, TPVF_HEADER_BYTES);
  return buffer;
}

function decodeTpvfFrame(arrayBuffer) {
  if (!(arrayBuffer instanceof ArrayBuffer) || arrayBuffer.byteLength < TPVF_HEADER_BYTES) {
    return { ok: false, error: 'Truncated TPVF packet' };
  }
  const bytes = new Uint8Array(arrayBuffer);
  for (let i = 0; i < TPVF_MAGIC.length; i += 1) {
    if (bytes[i] !== TPVF_MAGIC[i]) {
      return { ok: false, error: 'Invalid TPVF magic bytes' };
    }
  }
  const view = new DataView(arrayBuffer);
  const version = view.getUint8(4);
  if (version !== TPVF_VERSION) {
    return { ok: false, error: `Unsupported TPVF version: ${version}` };
  }
  const codec = view.getUint8(5);
  if (codec !== TPVF_CODEC_H264 && codec !== TPVF_CODEC_VP8 && codec !== TPVF_CODEC_JPEG) {
    return { ok: false, error: `Unsupported TPVF codec: ${codec}` };
  }
  const rotation = view.getUint8(6);
  if (rotation > 3) {
    return { ok: false, error: `Invalid TPVF rotation: ${rotation}` };
  }
  const flags = view.getUint8(7);
  if (flags !== 0 && flags !== 1) {
    return { ok: false, error: `Invalid TPVF flags: ${flags}` };
  }

  const displayId = view.getUint32(8, false);
  const sequence = view.getBigUint64(12, false);
  const timestampUs = view.getBigUint64(20, false);
  const width = view.getUint32(28, false);
  const height = view.getUint32(32, false);
  const payloadLen = view.getUint32(36, false);

  if (width < 1 || width > TPVF_MAX_DIMENSION_PX || height < 1 || height > TPVF_MAX_DIMENSION_PX) {
    return { ok: false, error: `Invalid TPVF dimensions: ${width}x${height}` };
  }
  if (payloadLen === 0 || payloadLen > TPVF_MAX_PAYLOAD_BYTES) {
    return { ok: false, error: `Invalid TPVF payload length: ${payloadLen}` };
  }
  if (arrayBuffer.byteLength !== TPVF_HEADER_BYTES + payloadLen) {
    return { ok: false, error: 'TPVF payload length mismatch' };
  }

  return {
    ok: true,
    frame: {
      codec,
      rotation,
      keyframe: flags === 1,
      displayId,
      sequence,
      timestampUs,
      width,
      height,
      payload: new Uint8Array(arrayBuffer, TPVF_HEADER_BYTES, payloadLen),
    },
  };
}

// ============================================================================
// Safe DOM Construction Helpers (Zero HTML string sinks)
// ============================================================================

function el(tag, attrs = null, ...children) {
  const node = document.createElement(tag);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (value === null || value === undefined || value === false) continue;
      if (key === 'className') {
        node.className = value;
      } else if (key === 'text') {
        node.textContent = String(value);
      } else if (key === 'dataset' && typeof value === 'object') {
        for (const [dKey, dVal] of Object.entries(value)) {
          if (dVal !== undefined && dVal !== null) {
            node.dataset[dKey] = String(dVal);
          }
        }
      } else if (key.startsWith('on') && typeof value === 'function') {
        node.addEventListener(key.slice(2).toLowerCase(), value);
      } else if (value === true) {
        node.setAttribute(key, '');
      } else {
        node.setAttribute(key, String(value));
      }
    }
  }
  for (const child of children.flat()) {
    if (child === null || child === undefined || child === false) continue;
    if (child instanceof Node) {
      node.appendChild(child);
    } else {
      node.appendChild(document.createTextNode(String(child)));
    }
  }
  return node;
}

function byId(id) {
  return document.getElementById(id);
}

const RICH_TEXT_TOKEN_RE =
  /`([^`\n]+)`|\*\*([^*\n]+?)\*\*|(https?:\/\/[^\s<>"'`]+)|(^|[\s(\[（【,，:：;；])(@[a-zA-Z0-9][a-zA-Z0-9._-]{0,39}|@[\u4e00-\u9fff]{1,16})/g;

function parseSafeHttpUrl(raw) {
  let candidate = String(raw || '');
  let trailing = '';
  while (candidate.length > 0 && /[.,;:!?)]$/.test(candidate)) {
    if (candidate.endsWith(')')) {
      const opens = (candidate.match(/\(/g) || []).length;
      const closes = (candidate.match(/\)/g) || []).length;
      if (closes <= opens) break;
    }
    trailing = candidate.slice(-1) + trailing;
    candidate = candidate.slice(0, -1);
  }
  try {
    const parsed = new URL(candidate);
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
      return { href: parsed.href, label: candidate, trailing };
    }
  } catch {
    // Malformed or disallowed URL scheme; fall back to plain text node
  }
  return null;
}

function renderFormattedText(container, text) {
  container.replaceChildren();
  const str = String(text ?? '');
  if (!str) return container;

  RICH_TEXT_TOKEN_RE.lastIndex = 0;
  let lastIndex = 0;
  let match;

  while ((match = RICH_TEXT_TOKEN_RE.exec(str)) !== null) {
    if (match.index > lastIndex) {
      container.appendChild(document.createTextNode(str.slice(lastIndex, match.index)));
    }
    const [, codeText, boldText, rawUrl, mentionPrefix, mentionHandle] = match;
    if (codeText !== undefined) {
      const codeEl = document.createElement('code');
      codeEl.className = 'inline-code';
      codeEl.textContent = codeText;
      container.appendChild(codeEl);
    } else if (boldText !== undefined) {
      const strongEl = document.createElement('strong');
      strongEl.textContent = boldText;
      container.appendChild(strongEl);
    } else if (rawUrl !== undefined) {
      const safe = parseSafeHttpUrl(rawUrl);
      if (safe) {
        const link = document.createElement('a');
        link.className = 'msg-link';
        link.href = safe.href;
        link.target = '_blank';
        link.rel = 'noopener noreferrer';
        link.textContent = safe.label;
        container.appendChild(link);
        if (safe.trailing) {
          container.appendChild(document.createTextNode(safe.trailing));
        }
      } else {
        container.appendChild(document.createTextNode(rawUrl));
      }
    } else if (mentionHandle !== undefined) {
      if (mentionPrefix) {
        container.appendChild(document.createTextNode(mentionPrefix));
      }
      const chip = document.createElement('span');
      chip.className = 'mention-chip';
      chip.textContent = mentionHandle;
      container.appendChild(chip);
    }
    lastIndex = RICH_TEXT_TOKEN_RE.lastIndex;
  }

  if (lastIndex < str.length) {
    container.appendChild(document.createTextNode(str.slice(lastIndex)));
  }
  return container;
}

const MAX_STREAM_UPLOAD_BYTES = 64 * 1024 * 1024;
const MESSAGE_PAGE_LIMIT = 50;

function formatBytes(size) {
  const n = Number(size) || 0;
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB`;
  return `${(n / (1024 * 1024)).toFixed(2)} MiB`;
}

// ============================================================================
// Application State
// ============================================================================

const state = {
  lang: 'en',
  activeView: 'panels',
  landingAppliedForUser: null,
  mobileNavOpen: false,
  serverVersion: null,
  serverVersionMeta: '',
  desktopNotificationsEnabled: false,
  auth: {
    initialized: true,
    demo: true,
    organization_name: 'Workdeck',
    authenticated: false,
    user: null,
    demo_users: [],
    oidc_enabled: false,
    oidc_display_name: 'Enterprise SSO',
    registration_mode: 'invite_only',
    allowed_domains: [],
    require_email_verification: true,
  },
  summary: null,

  // Enterprise Mail
  mailFolder: 'inbox', // inbox | sent | drafts | starred | archive | trash
  mailQuery: '',
  mailMessages: [],
  mailUnreadCount: 0,
  selectedMailId: null,
  mailComposeAttachments: [],
  mailComposeThreadId: null,
  mailComposeDraftId: null,
  mailSearchDebounceTimer: null,

  // Shared Team Drive
  driveFolders: [],
  driveFiles: [],
  selectedDriveFolderId: '', // '' means all folders
  driveQuery: '',
  highlightedDriveFileId: null,

  // In-App Infra Ops (Mail Server, Registration Policy, Managed Domains, Managed Servers)
  infraMailServer: null,
  infraRegistration: null,
  infraDomains: [],
  infraServers: [],
  editingDomainId: null,
  editingServerId: null,
  infraLastSuspendedRunId: null,

  // Messenger read receipts tracking
  markingReadIds: new Set(),

  // Directory, Org & Enterprise Ops
  departments: [],
  members: [],
  invites: [],
  adminLlm: null,
  incomingWebhooks: [],
  outgoingWebhooks: [],
  webhookDeliveries: [],
  lastCreatedIncomingWebhook: null,
  lastCreatedOutgoingWebhook: null,
  adminSso: null,
  adminStorage: null,
  adminAuditReport: null,
  pendingRestoreBundle: null,
  pendingRestoreFilename: '',

  // TOTP 2FA Account Security
  totpSetup: null,
  totpRecoveryCodes: [],

  // Realtime Presence (/ws/workspace)
  workspaceWs: null,
  workspaceWsStatus: 'disconnected',
  workspaceWsReconnectTimer: null,
  workspaceWsReconnectAttempt: 0,
  workspaceWsPingTimer: null,
  onlineUsers: [],
  typingPeers: new Map(), // key: `${channel}:${userId}` -> { displayName, channel, expiresAt }
  lastTypingEmitAt: 0,

  // Messenger
  channels: [],
  selectedChannelKey: 'general',
  messages: [],
  messagesNextCursor: null,
  loadingOlderMessages: false,
  channelMessageCounts: new Map(),
  pendingAttachments: [],
  activeThreadRootId: null,
  threadReplies: [],

  // Docs & Wiki
  docSpaces: [],
  docs: [],
  selectedDocId: null,
  docViewTab: 'blocks', // blocks | raw | history
  docComments: [],
  docHistory: [],
  backlinks: { uri: '', incoming: [], outgoing: [] },

  // Tasks & Kanban
  tasks: [],
  taskFilterPriority: '',
  taskFilterAssignee: '',
  highlightedTaskId: null,
  draggingTaskId: null,

  // Approvals
  approvalTab: 'oa', // oa | cordon
  approvalTemplates: [],
  approvals: [],
  approvalStatusFilter: '',
  consents: [],

  // Calendar & WebRTC Meeting Room
  calendarEvents: [],
  editingEventId: null,
  meeting: {
    active: false,
    meetingId: null,
    title: '',
    roomPanelId: null,
    ws: null,
    myPeerId: null,
    participants: new Map(), // peerId -> participant
    peers: new Map(), // peerId -> { pc, stream }
    localStream: null,
    screenStream: null,
    audioEnabled: false,
    videoEnabled: false,
    screenSharing: false,
    handRaised: false,
    chat: [],
  },

  // Conference Panels & TPVF Casting
  panels: [],
  selectedPanelId: null,
  actions: [],
  ws: null,
  wsPanelId: null,
  wsStatus: 'disconnected',
  wsReconnectTimer: null,
  wsReconnectAttempt: 0,
  frameCountWindow: 0,
  frameFps: 0,
  lastFpsTick: performance.now(),
  lastFrameMeta: { width: 0, height: 0, seq: 0n, bytes: 0, rotation: 0 },
  lastFrameBitmap: null,
  lastImageRect: { x: 0, y: 0, w: 960, h: 540 },
  activeTouch: null,
  lastMoveSentAt: 0,
  castMode: null,
  castStream: null,
  castVideoEl: null,
  castTimer: null,
  castSlideIndex: 0,
  castSeq: 1n,
  castBusy: false,
  offscreenCanvas: null,
  offscreenCtx: null,
  otaDemoLoaded: false,
  lastProvisionResult: null,

  // Copilot, SOPs & Audit
  copilotStatus: { llm_enabled: false, provider_name: '', model: '' },
  copilotHistory: [],
  sops: [],
  sopPending: [],
  latestSopTrace: null,
  auditEntries: [],
  auditVerified: null,

  // Global Search, Notifications & Consent Dialog
  notifications: null,
  notifOpen: false,
  notifDebounceTimer: null,
  notifFetchGen: 0,
  notifAbortController: null,
  paletteItems: [],
  paletteActiveIndex: -1,
  driveRenameFolderId: null,
  driveRenameGen: 0,
  drivePreviewGen: 0,
  drivePreviewAbortController: null,
  drivePreviewObjectUrl: null,
  searchDebounceTimer: null,
  searchFetchGen: 0,
  searchHits: [],
  activeConsentPrompt: null,
  deferredToasts: [],
};

// ============================================================================
// i18n Helpers
// ============================================================================

function t(key) {
  const dict = I18N[state.lang] || I18N.en;
  return dict[key] ?? I18N.en[key] ?? key;
}

function applyI18n() {
  document.documentElement.lang = state.lang === 'zh' ? 'zh-CN' : 'en';
  document.documentElement.setAttribute('data-lang', state.lang);

  for (const node of document.querySelectorAll('[data-i18n]')) {
    const key = node.dataset.i18n;
    if (key) node.textContent = t(key);
  }
  for (const node of document.querySelectorAll('[data-i18n-placeholder]')) {
    const key = node.dataset.i18nPlaceholder;
    if (key) node.setAttribute('placeholder', t(key));
  }

  const langBtn = byId('lang-toggle-btn');
  if (langBtn) {
    langBtn.textContent = state.lang === 'zh' ? 'English' : '中文';
    langBtn.setAttribute('aria-label', langBtn.textContent);
  }

  const navToggleBtn = byId('mobile-nav-toggle');
  if (navToggleBtn) {
    navToggleBtn.setAttribute('aria-label', t('topbar.menuOpen'));
  }
  const navCloseBtn = byId('mobile-nav-close');
  if (navCloseBtn) {
    navCloseBtn.setAttribute('aria-label', t('topbar.menuClose'));
  }
  const shortcutsBtn = byId('shortcuts-open-btn');
  if (shortcutsBtn) {
    shortcutsBtn.setAttribute('aria-label', t('topbar.shortcutsTitle'));
    shortcutsBtn.title = t('topbar.shortcutsTitle');
  }
  renderOfflineBanner();
  renderNotifyToggle();
  renderNotificationsCenter();
  if (byId('search-dialog')?.open) renderSearchResults();

  renderHeaderAndRail();
  renderMessengerView();
  renderMailView();
  renderDocsView();
  renderDriveView();
  renderTasksView();
  renderApprovalsView();
  renderCalendarView();
  renderPanelsView();
  renderCopilotView();
  renderSopsView();
  renderAuditTable();
  renderInfraView(false);
  renderDirectoryView();
  renderAuthOidcButton();
  renderAuthRegisterPolicyUI();
  renderTotpDialog();
  personalDesk?.translate();
  settingsCenter?.translate();
}

function initLanguageToggle() {
  const saved = window.localStorage.getItem('workdeck-lang');
  state.lang = saved === 'zh' || (!saved && navigator.language.startsWith('zh')) ? 'zh' : 'en';
  byId('lang-toggle-btn').addEventListener('click', () => {
    state.lang = state.lang === 'zh' ? 'en' : 'zh';
    window.localStorage.setItem('workdeck-lang', state.lang);
    applyI18n();
  });
}

// ============================================================================
// Resilient API & Normalization Utilities
// ============================================================================

async function apiRequest(path, options = {}) {
  const init = {
    signal: options.signal,
    method: options.method || 'GET',
    headers: {
      Accept: 'application/json',
      ...(options.rawBody !== undefined
        ? { 'Content-Type': 'application/json' }
        : options.body !== undefined
          ? { 'Content-Type': 'application/json' }
          : {}),
    },
    credentials: 'same-origin',
  };
  if (options.rawBody !== undefined) {
    init.body = options.rawBody;
  } else if (options.body !== undefined) {
    init.body = JSON.stringify(options.body);
  }
  const resp = await fetch(`${window.location.origin}${path}`, init);
  const rawText = await resp.text();
  let data = null;
  if (rawText) {
    try {
      data = JSON.parse(rawText);
    } catch {
      data = { raw: rawText };
    }
  }
  if (!resp.ok) {
    if (resp.status === 401 && !path.startsWith('/api/auth/')) {
      state.auth.authenticated = false;
      state.landingAppliedForUser = null;
      disconnectWorkspaceWebSocket(true);
      resetNotifications();
      personalDesk?.reset();
      settingsCenter?.reset();
      openAuthDialog();
    }
    const message =
      (data && (data.error || data.message || data.detail)) ||
      `HTTP ${resp.status} ${resp.statusText}`;
    const err = new Error(message);
    err.status = resp.status;
    err.code = data && data.code ? data.code : null;
    err.data = data;
    throw err;
  }
  return data;
}

async function streamUploadFile(file) {
  if (!file) throw new Error('No file selected.');
  if (file.size > MAX_STREAM_UPLOAD_BYTES) {
    throw new Error(t('messenger.uploadTooLarge'));
  }
  const resp = await fetch(`${window.location.origin}/api/files/stream`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: {
      Accept: 'application/json',
      'X-Workdeck-Filename': encodeURIComponent(file.name),
      'Content-Type': file.type || 'application/octet-stream',
    },
    body: file,
  });
  const rawText = await resp.text();
  let res = null;
  if (rawText) {
    try {
      res = JSON.parse(rawText);
    } catch {
      res = { raw: rawText };
    }
  }
  if (!resp.ok) {
    if (resp.status === 401) {
      state.auth.authenticated = false;
      state.landingAppliedForUser = null;
      disconnectWorkspaceWebSocket(true);
      resetNotifications();
      personalDesk?.reset();
      settingsCenter?.reset();
      openAuthDialog();
    }
    const msg =
      (res && (res.error || res.message || res.detail)) ||
      `HTTP ${resp.status} ${resp.statusText}`;
    throw new Error(msg);
  }
  return res && res.file ? res.file : null;
}

function extractList(data, keys) {
  if (Array.isArray(data)) return data;
  if (data && typeof data === 'object') {
    for (const key of keys) {
      if (Array.isArray(data[key])) return data[key];
    }
  }
  return [];
}

function formatTimestamp(ts) {
  if (!ts) return '—';
  const date = new Date(ts);
  if (Number.isNaN(date.getTime())) return String(ts);
  const locale = state.lang === 'zh' ? 'zh-CN' : undefined;
  return date.toLocaleString(locale, {
    month: 'short',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

function shortHash(hex, len = 14) {
  if (!hex || typeof hex !== 'string') return '—';
  if (hex.length <= len) return hex;
  return `${hex.slice(0, len)}…`;
}

function normalizeChannelSlug(raw) {
  return String(raw || '')
    .trim()
    .replace(/^#+/, '')
    .toLowerCase();
}

function currentUser() {
  return state.auth.user || null;
}

function isAdminOrOwner() {
  const u = currentUser();
  return Boolean(u && (u.role === 'owner' || u.role === 'admin'));
}

function isOperatorOrAdmin() {
  const u = currentUser();
  return Boolean(u && (u.role === 'owner' || u.role === 'admin' || u.role === 'operator'));
}

function resolveUserName(idOrEmail) {
  if (!idOrEmail) return '—';
  const found = state.members.find(
    (m) => m.id === idOrEmail || m.email === idOrEmail,
  );
  return found ? found.display_name : String(idOrEmail);
}

function userInitials(name) {
  const clean = String(name || 'W').trim();
  if (!clean) return 'W';
  return clean.slice(0, 1).toUpperCase();
}

function entityRefToUri(ref) {
  if (!ref) return '';
  if (typeof ref === 'string') return ref;
  if (ref.uri) return String(ref.uri);
  if (ref.kind && ref.id) return `workgraph://${ref.kind}/${ref.id}`;
  return String(ref);
}

function docIdFromDoc(doc) {
  if (!doc) return '';
  if (doc.id) return String(doc.id);
  if (doc.doc_ref && typeof doc.doc_ref === 'object' && doc.doc_ref.id) {
    return String(doc.doc_ref.id);
  }
  if (typeof doc.doc_ref === 'string' && doc.doc_ref.includes('/')) {
    return doc.doc_ref.split('/').pop() || '';
  }
  return '';
}

function docUriFromDoc(doc) {
  if (!doc) return '';
  if (doc.uri) return String(doc.uri);
  if (doc.doc_ref) return entityRefToUri(doc.doc_ref);
  const id = docIdFromDoc(doc);
  return id ? `workgraph://document/${id}` : '';
}

function normalizePrompt(raw) {
  if (!raw || typeof raw !== 'object') return null;
  return {
    requestId: raw.requestId || raw.request_id || '',
    action: raw.action || '',
    summary: raw.summary || t('consent.summary'),
    paramsPreview: raw.paramsPreview !== undefined ? raw.paramsPreview : raw.params_preview,
    paramsDigest: raw.paramsDigest || raw.params_digest || '',
    principalId: raw.principalId || raw.principal_id || 'alice@example.com',
    agentId: raw.agentId || raw.agent_id || null,
    createdAt: raw.createdAt || raw.created_at || '',
    expiresAt: raw.expiresAt || raw.expires_at || '',
  };
}

function normalizeRiskTier(tier) {
  if (!tier) return null;
  const key = String(tier).toLowerCase();
  if (RISK_META[key]) return key;
  if (key.includes('l0')) return 'l0_read_only';
  if (key.includes('l1')) return 'l1_reversible_draft';
  if (key.includes('l2')) return 'l2_human_consent';
  if (key.includes('l3')) return 'l3_forbidden';
  return null;
}

function renderRiskPill(tier) {
  const key = normalizeRiskTier(tier);
  if (!key) {
    return el('span', { className: 'badge-neutral', text: tier ? String(tier) : 'Unknown' });
  }
  const meta = RISK_META[key];
  return el('span', {
    className: `risk-pill ${meta.pillClass}`,
    text: state.lang === 'zh' ? meta.labelZh : meta.labelEn,
  });
}

function describeAuditOutcome(outcome) {
  if (!outcome) return { label: '—', tone: 'status-neutral', detail: '' };
  if (typeof outcome === 'string') {
    const low = outcome.toLowerCase();
    if (low === 'allowed') {
      return { label: state.lang === 'zh' ? '✓ 允许' : '✓ Allowed', tone: 'status-ok', detail: '' };
    }
    if (low === 'consent_required') {
      return {
        label: state.lang === 'zh' ? '⏳ 待人工签批' : '⏳ Consent Required',
        tone: 'status-warn',
        detail: '',
      };
    }
    return { label: outcome, tone: 'status-neutral', detail: '' };
  }
  if (outcome.denied) {
    const reason = typeof outcome.denied === 'string' ? outcome.denied : outcome.denied.reason || '';
    return { label: state.lang === 'zh' ? '✕ 拒绝' : '✕ Denied', tone: 'status-danger', detail: reason };
  }
  if (outcome.failed) {
    const err = typeof outcome.failed === 'string' ? outcome.failed : outcome.failed.error || '';
    return { label: state.lang === 'zh' ? '! 失败' : '! Failed', tone: 'status-danger', detail: err };
  }
  return { label: JSON.stringify(outcome), tone: 'status-neutral', detail: '' };
}

function renderDocToMarkdown(doc) {
  if (!doc) return '';
  if (typeof doc.markdown === 'string') return doc.markdown;
  const lines = [`# ${doc.title || docIdFromDoc(doc)}`];
  const blocks = Array.isArray(doc.blocks) ? doc.blocks : [];
  for (const block of blocks) {
    const k = block.kind || {};
    switch (k.type) {
      case 'heading': {
        const level = Math.min(6, Math.max(1, Number(k.level) || 2));
        lines.push(`${'#'.repeat(level)} ${k.text || ''}`);
        break;
      }
      case 'paragraph':
        lines.push(k.text || '');
        break;
      case 'checklist_item':
        lines.push(`- [${k.checked ? 'x' : ' '}] ${k.text || ''}`);
        break;
      case 'code_fence':
        lines.push(`\`\`\`${k.language || ''}\n${k.code || ''}\n\`\`\``);
        break;
      case 'callout': {
        const tag = k.tone === 'critical' ? 'CAUTION' : k.tone === 'warning' ? 'WARNING' : 'NOTE';
        lines.push(`> [!${tag}] ${k.text || ''}`);
        break;
      }
      case 'entity_embed':
        lines.push(`> Embedded [${k.caption || 'Entity'}](${entityRefToUri(k.target)})`);
        break;
      default:
        lines.push(JSON.stringify(block));
        break;
    }
  }
  return lines.join('\n\n');
}

async function copyText(text, label, triggerBtn = null) {
  try {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
      await navigator.clipboard.writeText(text);
    } else {
      const ta = el('textarea', { className: 'visually-hidden' });
      ta.value = text;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      ta.remove();
    }
    const msg = `${t('common.copied')}: ${label || text}`;
    const btn =
      triggerBtn ||
      (document.activeElement &&
      document.activeElement.tagName === 'BUTTON' &&
      document.activeElement.closest('dialog[open]')
        ? document.activeElement
        : null);
    if (btn && anyModalDialogOpen()) {
      const orig = btn.dataset.origCopyLabel || btn.textContent;
      btn.dataset.origCopyLabel = orig;
      btn.textContent = `✓ ${t('common.copied')}`;
      announceToScreenReader(msg);
      window.setTimeout(() => {
        if (btn.dataset.origCopyLabel) {
          btn.textContent = btn.dataset.origCopyLabel;
          delete btn.dataset.origCopyLabel;
        }
      }, 1600);
    } else {
      showToast(msg, 'ok');
    }
  } catch (err) {
    showToast(`Copy failed: ${err.message}`, 'warn');
  }
}

// ============================================================================
// Accessible Notifications (suppressed while any modal <dialog> is open)
// ============================================================================

function anyModalDialogOpen() {
  for (const d of document.querySelectorAll('dialog')) {
    if (d.open) return true;
  }
  return false;
}

function announceToScreenReader(message) {
  if (typeof document.ariaNotify === 'function') {
    try {
      document.ariaNotify(message);
      return;
    } catch {
      // Fallback to live region
    }
  }
  const announcer = byId('sr-announcer');
  if (announcer) {
    announcer.textContent = '';
    window.setTimeout(() => {
      announcer.textContent = message;
    }, 25);
  }
}

function showToast(message, tone = 'info') {
  if (anyModalDialogOpen()) {
    state.deferredToasts.push({ message, tone });
    return;
  }

  const region = byId('toast-region');
  if (!region) return;

  const toneClass =
    tone === 'ok'
      ? 'toast-ok'
      : tone === 'warn'
        ? 'toast-warn'
        : tone === 'danger'
          ? 'toast-danger'
          : 'toast-info';

  const prefix =
    tone === 'ok' ? '✓ ' : tone === 'warn' ? '⚠ ' : tone === 'danger' ? '✕ ' : 'ℹ ';

  let dismissTimer = null;
  let paused = false;

  const toastEl = el('div', { className: `toast-item ${toneClass}` });
  const textSpan = el('span', { text: `${prefix}${message}` });
  const closeBtn = el('button', {
    type: 'button',
    className: 'toast-close',
    'aria-label': t('common.close'),
    text: t('common.close'),
  });

  const removeToast = () => {
    if (dismissTimer) window.clearTimeout(dismissTimer);
    const wasFocused = toastEl.contains(document.activeElement);
    const nextToast = toastEl.nextElementSibling || toastEl.previousElementSibling;
    toastEl.remove();
    if (wasFocused && nextToast) {
      const btn = nextToast.querySelector('button');
      if (btn) btn.focus();
    }
  };

  closeBtn.addEventListener('click', removeToast);
  toastEl.addEventListener('focusin', () => {
    paused = true;
    if (dismissTimer) window.clearTimeout(dismissTimer);
  });
  toastEl.addEventListener('focusout', () => {
    paused = false;
    dismissTimer = window.setTimeout(() => {
      if (!paused) removeToast();
    }, 4500);
  });
  toastEl.addEventListener('pointerenter', () => {
    paused = true;
    if (dismissTimer) window.clearTimeout(dismissTimer);
  });
  toastEl.addEventListener('pointerleave', () => {
    paused = false;
    dismissTimer = window.setTimeout(() => {
      if (!paused) removeToast();
    }, 3500);
  });

  toastEl.append(textSpan, closeBtn);
  region.appendChild(toastEl);

  while (region.children.length > 4) {
    region.firstElementChild.remove();
  }

  announceToScreenReader(message);
  dismissTimer = window.setTimeout(() => {
    if (!paused) removeToast();
  }, 5500);
}

function flushDeferredToasts() {
  if (anyModalDialogOpen()) return;
  const queue = state.deferredToasts.splice(0, state.deferredToasts.length);
  for (const item of queue) {
    showToast(item.message, item.tone);
  }
}

function setBanner(id, message, tone = 'info') {
  const box = byId(id);
  if (!box) return;
  if (!message) {
    box.hidden = true;
    box.textContent = '';
    return;
  }
  box.hidden = false;
  box.className = `inline-banner tone-${tone}`;
  box.textContent = message;
}

// ============================================================================
// Theme Switcher (respects system color-scheme by default)
// ============================================================================

function initThemeSwitcher() {
  const saved = window.localStorage.getItem('workdeck-theme') || 'system';
  applyTheme(saved);
  for (const btn of document.querySelectorAll('.theme-btn')) {
    btn.addEventListener('click', () => {
      const choice = btn.dataset.themeChoice || 'system';
      window.localStorage.setItem('workdeck-theme', choice);
      applyTheme(choice);
    });
  }
}

function applyTheme(choice) {
  const root = document.documentElement;
  if (choice === 'light' || choice === 'dark') {
    root.setAttribute('data-theme', choice);
  } else {
    root.removeAttribute('data-theme');
  }
  for (const btn of document.querySelectorAll('.theme-btn')) {
    const active = (btn.dataset.themeChoice || 'system') === choice;
    btn.setAttribute('aria-pressed', active ? 'true' : 'false');
  }
}

// ============================================================================
// Navigation, Mobile Responsive Drawer & View Switching (8 Workspace Modules)
// ============================================================================

const MOBILE_NAV_MQ = window.matchMedia('(max-width: 959px)');

function openMobileNavDrawer() {
  if (!MOBILE_NAV_MQ.matches) return;
  const rail = byId('workspace-nav-rail');
  const backdrop = byId('mobile-nav-backdrop');
  const toggleBtn = byId('mobile-nav-toggle');
  const column = byId('workspace-column');
  if (!rail || !backdrop || !toggleBtn) return;

  state.mobileNavOpen = true;
  rail.classList.add('is-open');
  rail.setAttribute('role', 'dialog');
  rail.setAttribute('aria-modal', 'true');
  backdrop.hidden = false;
  toggleBtn.setAttribute('aria-expanded', 'true');
  if (column) column.inert = true;

  const closeBtn = byId('mobile-nav-close');
  if (closeBtn) {
    closeBtn.focus({ preventScroll: true });
  }
}

function closeMobileNavDrawer(restoreFocus = true) {
  const rail = byId('workspace-nav-rail');
  const backdrop = byId('mobile-nav-backdrop');
  const toggleBtn = byId('mobile-nav-toggle');
  const column = byId('workspace-column');
  const wasOpen = state.mobileNavOpen;

  state.mobileNavOpen = false;
  if (rail) {
    rail.classList.remove('is-open');
    rail.removeAttribute('role');
    rail.removeAttribute('aria-modal');
  }
  if (backdrop) backdrop.hidden = true;
  if (toggleBtn) toggleBtn.setAttribute('aria-expanded', 'false');
  if (column) column.inert = false;

  if (wasOpen && restoreFocus && toggleBtn && MOBILE_NAV_MQ.matches) {
    toggleBtn.focus({ preventScroll: true });
  }
}

function initMobileNavDrawer() {
  const toggleBtn = byId('mobile-nav-toggle');
  const closeBtn = byId('mobile-nav-close');
  const backdrop = byId('mobile-nav-backdrop');

  if (toggleBtn) {
    toggleBtn.addEventListener('click', () => {
      if (state.mobileNavOpen) {
        closeMobileNavDrawer(true);
      } else {
        openMobileNavDrawer();
      }
    });
  }
  if (closeBtn) {
    closeBtn.addEventListener('click', () => closeMobileNavDrawer(true));
  }
  if (backdrop) {
    backdrop.addEventListener('click', () => closeMobileNavDrawer(true));
  }

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && state.mobileNavOpen && !anyModalDialogOpen()) {
      e.preventDefault();
      closeMobileNavDrawer(true);
    }
  });

  const handleViewportChange = (ev) => {
    if (!ev.matches && state.mobileNavOpen) {
      closeMobileNavDrawer(false);
    }
  };
  if (typeof MOBILE_NAV_MQ.addEventListener === 'function') {
    MOBILE_NAV_MQ.addEventListener('change', handleViewportChange);
  } else if (typeof MOBILE_NAV_MQ.addListener === 'function') {
    MOBILE_NAV_MQ.addListener(handleViewportChange);
  }
}

// ============================================================================
// Live Server Version Pill & Opt-In Browser Desktop Notifications
// ============================================================================

async function loadServerVersion() {
  try {
    const resp = await fetch(`${window.location.origin}/api/version`, {
      headers: { Accept: 'application/json' },
      credentials: 'same-origin',
    });
    if (!resp.ok) return;
    const data = await resp.json();
    const rawVer =
      (data && (data.version || data.app_version || data.server_version)) || '';
    const cleanVer = String(rawVer).trim();
    if (!cleanVer) return;
    state.serverVersion = cleanVer.startsWith('v') ? cleanVer : `v${cleanVer}`;
    const extras = [];
    if (data.git_sha) extras.push(String(data.git_sha).slice(0, 8));
    if (data.name) extras.push(String(data.name));
    state.serverVersionMeta = extras.join(' · ');
    renderServerVersionPill();
  } catch {
    // Gracefully ignored if /api/version is unavailable
  }
}

function renderServerVersionPill() {
  const pill = byId('server-version-pill');
  if (!pill) return;
  if (!state.serverVersion) {
    pill.hidden = true;
    return;
  }
  pill.hidden = false;
  pill.textContent = state.serverVersion;
  pill.title = state.serverVersionMeta
    ? `${state.serverVersion} (${state.serverVersionMeta})`
    : state.serverVersion;
}

const NOTIFY_STORAGE_KEY = 'workdeck-desktop-notify';

function renderNotifyToggle() {
  const btn = byId('notify-toggle-btn');
  const lbl = byId('notify-toggle-label');
  if (!btn || !lbl) return;
  const active =
    state.desktopNotificationsEnabled &&
    'Notification' in window &&
    window.Notification.permission === 'granted';
  btn.setAttribute('aria-pressed', active ? 'true' : 'false');
  btn.title = t('topbar.notifyTooltip');
  lbl.textContent = active ? t('topbar.notifyOn') : t('topbar.notifyOff');
}

function initDesktopNotifications() {
  const saved = window.localStorage.getItem(NOTIFY_STORAGE_KEY) === '1';
  state.desktopNotificationsEnabled =
    saved && 'Notification' in window && window.Notification.permission === 'granted';
  renderNotifyToggle();

  const btn = byId('notify-toggle-btn');
  if (!btn) return;
  btn.addEventListener('click', async () => {
    if (!('Notification' in window)) {
      showToast(t('notify.unsupported'), 'warn');
      return;
    }

    if (state.desktopNotificationsEnabled) {
      state.desktopNotificationsEnabled = false;
      window.localStorage.setItem(NOTIFY_STORAGE_KEY, '0');
      renderNotifyToggle();
      showToast(t('notify.disabled'), 'info');
      return;
    }

    let permission = window.Notification.permission;
    if (permission === 'default') {
      try {
        permission = await window.Notification.requestPermission();
      } catch {
        permission = 'denied';
      }
    }

    if (permission === 'granted') {
      state.desktopNotificationsEnabled = true;
      window.localStorage.setItem(NOTIFY_STORAGE_KEY, '1');
      renderNotifyToggle();
      showToast(t('notify.enabled'), 'ok');
    } else {
      state.desktopNotificationsEnabled = false;
      window.localStorage.setItem(NOTIFY_STORAGE_KEY, '0');
      renderNotifyToggle();
      showToast(t('notify.blocked'), 'warn');
    }
  });
}

function maybeSendDesktopNotification(title, body, tag, onActivate = null) {
  if (!state.desktopNotificationsEnabled) return;
  if (!document.hidden) return;
  if (!('Notification' in window) || window.Notification.permission !== 'granted') return;
  try {
    const n = new window.Notification(title, {
      body: String(body || '').slice(0, 180),
      icon: '/icon.svg',
      tag,
    });
    n.addEventListener('click', () => {
      window.focus();
      if (typeof onActivate === 'function') onActivate();
      n.close();
    });
  } catch {
    // Ignore platform Notification constructor errors
  }
}

function switchView(viewId, updateHash = true) {
  if (!VALID_VIEWS.includes(viewId)) return;
  if (viewId === 'infra' && state.auth.authenticated && !isOperatorOrAdmin()) {
    viewId = 'messenger';
  }
  state.activeView = viewId;
  if (viewId === 'today' && state.auth.authenticated) personalDesk?.open();
  if (viewId !== 'today') personalDesk?.pause();
  if (viewId === 'settings' && state.auth.authenticated) settingsCenter?.open();

  for (const id of VALID_VIEWS) {
    const section = byId(`view-${id}`);
    if (section) section.hidden = id !== viewId;
  }
  for (const btn of document.querySelectorAll('.nav-item')) {
    btn.setAttribute('aria-current', btn.dataset.view === viewId ? 'page' : 'false');
  }

  if (updateHash && window.location.hash !== `#${viewId}`) {
    window.history.replaceState(null, '', `#${viewId}`);
  }

  if (viewId === 'panels') {
    redrawPanelCanvas();
  } else if (viewId === 'messenger') {
    markNewestChannelMessageRead();
  } else if (viewId === 'mail' && state.auth.authenticated) {
    loadMail();
  } else if (viewId === 'drive' && state.auth.authenticated) {
    loadDrive();
  } else if (viewId === 'infra' && state.auth.authenticated && isOperatorOrAdmin()) {
    loadInfraData();
  }
}

function openSettings(initialTab = null) {
  if (initialTab) settingsCenter?.selectTab?.(initialTab);
  switchView('settings');
}

function initNavigation() {
  initMobileNavDrawer();
  for (const btn of document.querySelectorAll('.nav-item')) {
    btn.addEventListener('click', () => {
      switchView(btn.dataset.view);
      closeMobileNavDrawer(false);
    });
  }
  window.addEventListener('hashchange', () => {
    const hash = window.location.hash.replace(/^#/, '');
    if (VALID_VIEWS.includes(hash)) switchView(hash, false);
  });
  const initialHash = window.location.hash.replace(/^#/, '');
  switchView(VALID_VIEWS.includes(initialHash) ? initialHash : 'messenger', false);
}

// ============================================================================
// Header, Left Rail KPIs & Demo Persona Switcher
// ============================================================================

function renderHeaderAndRail() {
  const orgName =
    state.auth.organization_name ||
    (state.summary && state.summary.organization_name) ||
    'Workdeck';
  byId('org-name-label').textContent = orgName;

  const modePill = byId('server-mode-pill');
  const modeText = byId('server-mode-text');
  if (state.summary || state.auth.authenticated) {
    modePill.className = 'status-pill status-ok';
    modeText.textContent = state.auth.demo ? t('status.demoMode') : t('status.persistentMode');
  }

  // Real-time /ws/workspace pill
  const rtPill = byId('ws-realtime-pill');
  const rtText = byId('ws-realtime-text');
  if (state.workspaceWsStatus === 'connected') {
    rtPill.className = 'status-pill status-ok';
    rtText.textContent = state.lang === 'zh' ? '实时同步中' : 'RT: Live';
  } else if (state.workspaceWsStatus === 'connecting') {
    rtPill.className = 'status-pill status-warn';
    rtText.textContent = state.lang === 'zh' ? '实时连接中' : 'RT: Syncing';
  } else {
    rtPill.className = 'status-pill status-neutral';
    rtText.textContent = state.lang === 'zh' ? '实时离线' : 'RT: Offline';
  }

  const onlineCount = state.onlineUsers.length;
  byId('online-users-text').textContent = `${onlineCount} ${t('status.onlineSuffix')}`;

  // User card in rail + auth button + 2FA button + panel provisioning button
  const u = currentUser();
  const totpBtn = byId('totp-open-btn');
  const totpLabel = byId('totp-open-label');
  const provisionBtn = byId('panel-provision-btn');
  if (u) {
    byId('rail-user-avatar').textContent = userInitials(u.display_name || u.email);
    byId('rail-user-name').textContent = u.display_name || u.email;
    byId('rail-user-role').textContent = `${u.role} · ${u.email}`;
    byId('auth-account-btn').textContent = t('topbar.signOut');
    if (totpBtn && totpLabel) {
      totpBtn.hidden = false;
      totpBtn.classList.toggle('is-active', Boolean(u.totp_enabled));
      totpLabel.textContent = u.totp_enabled ? t('topbar.totpActive') : t('topbar.totpBtn');
    }
    if (provisionBtn) {
      provisionBtn.hidden = !isOperatorOrAdmin();
    }
    const presenterInput = byId('cast-presenter-name');
    if (presenterInput && !presenterInput.dataset.userEdited) {
      presenterInput.value = `${u.display_name || u.email} (Workdeck)`;
    }
  } else {
    byId('rail-user-avatar').textContent = '?';
    byId('rail-user-name').textContent = state.lang === 'zh' ? '未登录' : 'Signed Out';
    byId('rail-user-role').textContent = '—';
    byId('auth-account-btn').textContent = t('topbar.signIn');
    if (totpBtn) totpBtn.hidden = true;
    if (provisionBtn) provisionBtn.hidden = true;
  }

  // Demo Persona Switcher
  const switcherWrap = byId('demo-persona-switcher');
  const switcherSelect = byId('demo-persona-select');
  if (state.auth.demo && Array.isArray(state.auth.demo_users) && state.auth.demo_users.length > 0) {
    switcherWrap.hidden = false;
    const roleMap = {
      owner: 'Owner',
      admin: 'Admin',
      operator: 'IT Ops',
      member: 'Member',
      guest: 'Guest',
    };
    const activeId = u ? u.id : '';
    switcherSelect.replaceChildren(
      ...state.auth.demo_users.map((du) =>
        el('option', {
          value: du.id,
          selected: du.id === activeId,
          text: `${du.display_name} · ${roleMap[du.role] || du.role}`,
        }),
      ),
    );
  } else {
    switcherWrap.hidden = true;
  }

  // KPIs & Badges
  const onlinePanels = state.panels.filter((p) => p.online).length;
  byId('kpi-panels-online').textContent = `${onlinePanels}/${state.panels.length}`;

  const pendingOa = state.approvals.filter((a) => a.status === 'pending').length;
  const totalPendingApprovals = pendingOa + state.consents.length;
  byId('kpi-pending-approvals').textContent = String(totalPendingApprovals);
  byId('kpi-pending-sops').textContent = String(state.sopPending.length);

  const auditKpi = byId('kpi-audit-chain');
  if (state.auditVerified === true) {
    auditKpi.textContent = `✓ (${state.auditEntries.length})`;
  } else if (state.auditVerified === false) {
    auditKpi.textContent = '✕ Alert';
  } else {
    auditKpi.textContent = String(state.auditEntries.length);
  }

  byId('nav-badge-messenger').textContent = String(state.messages.length);

  const mailUnreadBadge = byId('badge-mail-unread');
  if (mailUnreadBadge) {
    mailUnreadBadge.textContent = String(state.mailUnreadCount);
    mailUnreadBadge.classList.toggle('has-alert', state.mailUnreadCount > 0);
  }

  byId('nav-badge-docs').textContent = String(state.docs.length);

  const driveBadge = byId('nav-badge-drive');
  if (driveBadge) {
    driveBadge.textContent = String(state.driveFiles.length);
  }

  byId('nav-badge-tasks').textContent = String(state.tasks.filter((tk) => tk.status !== 'done').length);

  const approvalsBadge = byId('nav-badge-approvals');
  approvalsBadge.textContent = String(totalPendingApprovals);
  approvalsBadge.classList.toggle('has-alert', totalPendingApprovals > 0);

  byId('nav-badge-calendar').textContent = String(state.calendarEvents.length);
  byId('nav-badge-panels').textContent = String(state.panels.length);

  const copilotBadge = byId('nav-badge-copilot');
  copilotBadge.textContent = String(state.sopPending.length || state.sops.length);
  copilotBadge.classList.toggle('has-alert', state.sopPending.length > 0);

  const navInfraBtn = byId('nav-item-infra');
  if (navInfraBtn) {
    const canSeeInfra = Boolean(u && isOperatorOrAdmin());
    navInfraBtn.hidden = !canSeeInfra;
    if (!canSeeInfra && state.activeView === 'infra') {
      switchView('messenger', false);
    }
  }
  const infraBadge = byId('nav-badge-infra');
  if (infraBadge) {
    infraBadge.textContent = String(state.infraDomains.length + state.infraServers.length);
  }

  byId('nav-badge-directory').textContent = String(state.members.length);

  // Pending approvals quick jump in topbar
  const jumpBtn = byId('pending-approvals-jump');
  const jumpLabel = byId('pending-approvals-jump-label');
  if (totalPendingApprovals > 0) {
    jumpBtn.hidden = false;
    jumpLabel.textContent =
      state.lang === 'zh'
        ? `${totalPendingApprovals} 项待审批`
        : `${totalPendingApprovals} Pending Approval${totalPendingApprovals === 1 ? '' : 's'}`;
  } else {
    jumpBtn.hidden = true;
  }
}

// ============================================================================
// Authentication & Demo Persona Switcher (#auth-dialog)
// ============================================================================

function renderAuthOidcButton() {
  const wrap = byId('auth-oidc-wrap');
  const btn = byId('auth-oidc-btn');
  if (!wrap || !btn) return;
  const enabled = Boolean(state.auth.oidc_enabled);
  wrap.hidden = !enabled;
  if (enabled) {
    const provider = (state.auth.oidc_display_name || 'SSO').trim();
    btn.textContent =
      state.lang === 'zh' ? `使用 ${provider} 单点登录` : `Sign in with ${provider}`;
  }
}

function resetAuthLoginTotpField() {
  const wrap = byId('auth-login-totp-wrap');
  const input = byId('auth-login-totp');
  if (wrap) wrap.hidden = true;
  if (input) input.value = '';
}

function renderAuthRegisterPolicyUI() {
  const mode = state.auth.registration_mode || 'invite_only';
  const domains = Array.isArray(state.auth.allowed_domains) ? state.auth.allowed_domains : [];
  const requireVerify = Boolean(state.auth.require_email_verification);
  const selfRegActive = mode === 'domain_allowlist' || mode === 'open';

  const hintEl = byId('auth-reg-policy-hint');
  if (hintEl) {
    if (mode === 'invite_only') {
      hintEl.textContent =
        state.lang === 'zh'
          ? '当前注册策略：仅邀请码注册（需要管理员签发的邀请码）。'
          : 'Registration Policy: Invite Only (requires an admin-issued invite code).';
    } else if (mode === 'domain_allowlist') {
      const domList = domains.length > 0 ? domains.join(', ') : '—';
      hintEl.textContent =
        state.lang === 'zh'
          ? `当前注册策略：企业域名白名单 (${domList}) — 可免邀请码直接用邮箱验证码注册。`
          : `Registration Policy: Domain Allowlist (${domList}) — self-register with email verification or an optional invite code.`;
    } else {
      hintEl.textContent =
        state.lang === 'zh'
          ? '当前注册策略：开放自助注册 — 可直接申请邮箱验证码完成注册（邀请码可选）。'
          : 'Registration Policy: Open Self-Registration — register directly with email verification (invite code optional).';
    }
  }

  const inviteInput = byId('auth-reg-invite');
  const inviteLabel = byId('auth-reg-invite-label');
  if (inviteInput) {
    inviteInput.required = !selfRegActive;
  }
  if (inviteLabel) {
    inviteLabel.textContent = selfRegActive
      ? state.lang === 'zh'
        ? '邀请码（可选）'
        : 'Invite Code (Optional)'
      : t('auth.inviteCode');
  }

  const verifyWrap = byId('auth-reg-verify-wrap');
  const codeInput = byId('auth-reg-code');
  if (verifyWrap) {
    verifyWrap.hidden = !selfRegActive;
  }
  if (codeInput) {
    codeInput.required = false;
    codeInput.placeholder = requireVerify ? '123456' : state.lang === 'zh' ? '可选 6 位验证码' : 'Optional 6-digit code';
  }
}

function selectAuthTab(tab) {
  for (const btn of document.querySelectorAll('[data-auth-tab]')) {
    btn.setAttribute('aria-pressed', btn.dataset.authTab === tab ? 'true' : 'false');
  }
  byId('auth-login-form').hidden = tab !== 'login';
  byId('auth-register-form').hidden = tab !== 'register';
  byId('auth-reset-form').hidden = tab !== 'reset';
  byId('auth-setup-form').hidden = tab !== 'setup';
  setBanner('auth-error-banner', '');
  if (tab !== 'login') resetAuthLoginTotpField();
  if (tab === 'register') renderAuthRegisterPolicyUI();
  renderAuthOidcButton();

  const focusMap = {
    login: 'auth-login-email',
    register: state.auth.registration_mode === 'invite_only' ? 'auth-reg-invite' : 'auth-reg-email',
    reset: 'auth-reset-email',
    setup: byId('auth-personal').checked ? 'auth-setup-name' : 'auth-setup-org',
  };
  const target = byId(focusMap[tab]);
  if (target) target.focus();
}

function openAuthDialog(preferredTab = null) {
  const dialog = byId('auth-dialog');
  if (!dialog) return;

  const setupTabBtn = document.querySelector('[data-auth-tab="setup"]');
  if (setupTabBtn) {
    setupTabBtn.hidden = Boolean(state.auth.initialized);
  }
  const tab = preferredTab || (!state.auth.initialized ? 'setup' : 'login');

  resetAuthLoginTotpField();
  renderAuthOidcButton();
  renderAuthRegisterPolicyUI();
  setBanner('auth-reg-demo-code-banner', '');
  setBanner('auth-reset-demo-code-banner', '');
  dialog.returnValue = '';
  if (!dialog.open) {
    dialog.showModal();
  }
  selectAuthTab(tab);
}

async function loadAuthStatus() {
  try {
    const data = await apiRequest('/api/auth/status');
    if (data.user?.id !== state.auth.user?.id || !data.authenticated) {
      state.landingAppliedForUser = null;
      resetNotifications();
      personalDesk?.reset();
      settingsCenter?.reset();
    }
    state.auth = {
      personal: Boolean(data.personal),
      initialized: Boolean(data.initialized),
      demo: Boolean(data.demo),
      organization_name: data.organization_name || 'Workdeck',
      authenticated: Boolean(data.authenticated),
      user: data.user || null,
      demo_users: Array.isArray(data.demo_users) ? data.demo_users : [],
      oidc_enabled: Boolean(data.oidc_enabled),
      oidc_display_name: data.oidc_display_name || 'Enterprise SSO',
      registration_mode: data.registration_mode || 'invite_only',
      allowed_domains: Array.isArray(data.allowed_domains) ? data.allowed_domains : [],
      require_email_verification: data.require_email_verification !== false,
    };
    renderHeaderAndRail();
    renderAuthOidcButton();
    renderAuthRegisterPolicyUI();
    return state.auth;
  } catch {
    const modePill = byId('server-mode-pill');
    const modeText = byId('server-mode-text');
    if (modePill && modeText) {
      modePill.className = 'status-pill status-danger';
      modeText.textContent = t('status.unreachable');
    }
    return state.auth;
  }
}

function initAuthHandlers() {
  const dialog = byId('auth-dialog');

  dialog.addEventListener('close', () => {
    dialog.returnValue = '';
    resetAuthLoginTotpField();
    setBanner('auth-reg-demo-code-banner', '');
    setBanner('auth-reset-demo-code-banner', '');
    flushDeferredToasts();
  });

  for (const btn of document.querySelectorAll('[data-auth-tab]')) {
    btn.addEventListener('click', () => selectAuthTab(btn.dataset.authTab));
  }

  byId('auth-cancel-btn').addEventListener('click', () => dialog.close('cancel'));
  for (const btn of document.querySelectorAll('.auth-close-trigger')) {
    btn.addEventListener('click', () => dialog.close('cancel'));
  }

  byId('auth-login-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('auth-error-banner', '');
    const totpWrap = byId('auth-login-totp-wrap');
    const totpInput = byId('auth-login-totp');
    const totpCode = totpInput ? totpInput.value.trim() : '';
    const payload = {
      email: byId('auth-login-email').value.trim(),
      password: byId('auth-login-password').value,
    };
    if (totpCode) {
      payload.totp_code = totpCode;
    }
    try {
      await apiRequest('/api/auth/login', {
        method: 'POST',
        body: payload,
      });
      byId('auth-login-password').value = '';
      resetAuthLoginTotpField();
      dialog.close('authenticated');
      await onAuthenticatedRefresh();
      showToast(state.lang === 'zh' ? '登录成功' : 'Signed in successfully.', 'ok');
    } catch (err) {
      if (err.status === 401 && err.data && err.data.totp_required) {
        if (totpWrap) totpWrap.hidden = false;
        setBanner('auth-error-banner', t('auth.totpPrompt'), 'warn');
        if (totpInput) totpInput.focus();
        return;
      }
      setBanner('auth-error-banner', err.message, 'danger');
    }
  });

  byId('auth-reg-send-code-btn').addEventListener('click', async () => {
    setBanner('auth-error-banner', '');
    setBanner('auth-reg-demo-code-banner', '');
    const email = byId('auth-reg-email').value.trim();
    if (!email) {
      setBanner(
        'auth-error-banner',
        state.lang === 'zh' ? '请先输入注册邮箱地址。' : 'Enter your email address first.',
        'warn',
      );
      byId('auth-reg-email').focus();
      return;
    }
    try {
      const res = await apiRequest('/api/auth/register/request-code', {
        method: 'POST',
        body: { email },
      });
      if (res && res.demo_code) {
        setBanner(
          'auth-reg-demo-code-banner',
          state.lang === 'zh'
            ? `✓ 验证码已发送（演示模式验证码: ${res.demo_code}）`
            : `✓ Verification code sent (demo_code: ${res.demo_code})`,
          'ok',
        );
        byId('auth-reg-code').value = res.demo_code;
      } else {
        setBanner(
          'auth-reg-demo-code-banner',
          state.lang === 'zh'
            ? '✓ 6 位邮箱验证码已发送，请检查收件箱。'
            : '✓ 6-digit verification code sent. Check your inbox.',
          'ok',
        );
      }
      byId('auth-reg-code').focus();
    } catch (err) {
      setBanner('auth-error-banner', err.message, 'danger');
    }
  });

  byId('auth-register-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('auth-error-banner', '');
    const inviteCode = byId('auth-reg-invite').value.trim();
    const verifyCode = byId('auth-reg-code').value.trim();
    const payload = {
      email: byId('auth-reg-email').value.trim(),
      display_name: byId('auth-reg-name').value.trim(),
      title: byId('auth-reg-title').value.trim() || undefined,
      password: byId('auth-reg-password').value,
    };
    if (inviteCode) payload.invite_code = inviteCode;
    if (verifyCode) payload.verification_code = verifyCode;
    try {
      await apiRequest('/api/auth/register', {
        method: 'POST',
        body: payload,
      });
      byId('auth-reg-password').value = '';
      byId('auth-reg-code').value = '';
      byId('auth-reg-invite').value = '';
      setBanner('auth-reg-demo-code-banner', '');
      dialog.close('registered');
      await onAuthenticatedRefresh();
      showToast(state.lang === 'zh' ? '注册并加入工作区成功' : 'Joined workspace successfully.', 'ok');
    } catch (err) {
      setBanner('auth-error-banner', err.message, 'danger');
    }
  });

  byId('auth-reset-request-btn').addEventListener('click', async () => {
    setBanner('auth-error-banner', '');
    setBanner('auth-reset-demo-code-banner', '');
    const email = byId('auth-reset-email').value.trim();
    if (!email) {
      setBanner(
        'auth-error-banner',
        state.lang === 'zh' ? '请先输入账号邮箱地址。' : 'Enter your account email first.',
        'warn',
      );
      byId('auth-reset-email').focus();
      return;
    }
    try {
      const res = await apiRequest('/api/auth/password/request-reset', {
        method: 'POST',
        body: { email },
      });
      if (res && res.demo_code) {
        setBanner(
          'auth-reset-demo-code-banner',
          state.lang === 'zh'
            ? `✓ 重置验证码已发送（演示模式重置码: ${res.demo_code}）`
            : `✓ Reset code sent (demo_code: ${res.demo_code})`,
          'ok',
        );
        byId('auth-reset-code').value = res.demo_code;
      } else {
        setBanner(
          'auth-reset-demo-code-banner',
          state.lang === 'zh'
            ? '✓ 如该邮箱存在对应账号，6 位重置验证码已发送。'
            : '✓ If an account matches this email, a 6-digit reset code has been dispatched.',
          'ok',
        );
      }
      byId('auth-reset-code').focus();
    } catch (err) {
      setBanner('auth-error-banner', err.message, 'danger');
    }
  });

  byId('auth-reset-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('auth-error-banner', '');
    const email = byId('auth-reset-email').value.trim();
    const code = byId('auth-reset-code').value.trim();
    const newPassword = byId('auth-reset-new-password').value;
    try {
      await apiRequest('/api/auth/password/reset', {
        method: 'POST',
        body: { email, code, new_password: newPassword },
      });
      byId('auth-reset-code').value = '';
      byId('auth-reset-new-password').value = '';
      setBanner('auth-reset-demo-code-banner', '');
      byId('auth-login-email').value = email;
      selectAuthTab('login');
      setBanner(
        'auth-error-banner',
        state.lang === 'zh'
          ? '✓ 密码已重置，所有旧会话已吊销，请使用新密码登录。'
          : '✓ Password reset complete and prior sessions revoked. Sign in with your new password.',
        'ok',
      );
      showToast(state.lang === 'zh' ? '密码重置成功' : 'Password reset successfully.', 'ok');
    } catch (err) {
      setBanner('auth-error-banner', err.message, 'danger');
    }
  });

  byId('auth-personal').addEventListener('change', (event) => {
    byId('auth-organization-field').hidden = event.target.checked;
    byId('auth-setup-org').required = !event.target.checked;
  });
  byId('auth-setup-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('auth-error-banner', '');
    try {
      await apiRequest('/api/auth/setup', {
        method: 'POST',
        body: {
          personal: byId('auth-personal').checked,
          organization_name: byId('auth-personal').checked ? '' : byId('auth-setup-org').value.trim(),
          email: byId('auth-setup-email').value.trim(),
          display_name: byId('auth-setup-name').value.trim(),
          password: byId('auth-setup-password').value,
        },
      });
      byId('auth-setup-password').value = '';
      dialog.close('setup');
      await onAuthenticatedRefresh();
      showToast(state.lang === 'zh' ? '工作空间已创建' : 'Workspace created.', 'ok');
    } catch (err) {
      setBanner('auth-error-banner', err.message, 'danger');
    }
  });

  byId('demo-persona-select').addEventListener('change', async (e) => {
    const userId = e.target.value;
    if (!userId) return;
    try {
      const res = await apiRequest('/api/auth/demo-switch', {
        method: 'POST',
        body: { user_id: userId },
      });
      const label = (res && res.user && res.user.display_name) || userId;
      await onAuthenticatedRefresh();
      showToast(
        state.lang === 'zh' ? `已切换身份为 ${label}` : `Switched active persona to ${label}.`,
        'ok',
      );
    } catch (err) {
      showToast(`Persona switch failed: ${err.message}`, 'danger');
    }
  });

  byId('auth-account-btn').addEventListener('click', async () => {
    if (!state.auth.authenticated) {
      openAuthDialog();
      return;
    }
    try {
      await apiRequest('/api/auth/logout', { method: 'POST' });
      disconnectWorkspaceWebSocket();
      resetNotifications();
      const status = await loadAuthStatus();
      if (!status.authenticated) {
        openAuthDialog('login');
      } else {
        await onAuthenticatedRefresh();
        showToast(
          state.lang === 'zh' ? '已重置会话（演示模式自动回退默认账号）' : 'Session cleared (demo default active).',
          'info',
        );
      }
    } catch (err) {
      showToast(`Logout error: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// TOTP Two-Factor Authentication Dialog (#totp-dialog)
// ============================================================================

function renderTotpDialog() {
  const u = currentUser();
  const enabled = Boolean(u && u.totp_enabled);
  const statusPill = byId('totp-status-pill');
  const setupPane = byId('totp-setup-pane');
  const disablePane = byId('totp-disable-pane');
  const setupDetails = byId('totp-setup-details');
  const recoveryPane = byId('totp-recovery-pane');
  const recoveryList = byId('totp-recovery-codes-list');
  const startBtn = byId('totp-start-setup-btn');
  if (!statusPill || !setupPane || !disablePane) return;

  statusPill.className = `status-pill ${enabled ? 'status-ok' : 'status-neutral'}`;
  statusPill.textContent = enabled ? t('totp.statusActive') : t('totp.statusDisabled');

  const showingRecovery = state.totpRecoveryCodes.length > 0;
  if (showingRecovery) {
    setupPane.hidden = false;
    disablePane.hidden = true;
    if (startBtn) startBtn.hidden = true;
    if (setupDetails) setupDetails.hidden = true;
    if (recoveryPane) recoveryPane.hidden = false;
    if (recoveryList) {
      recoveryList.replaceChildren(
        ...state.totpRecoveryCodes.map((code) =>
          el('span', { className: 'recovery-code-pill', text: code }),
        ),
      );
    }
    return;
  }

  if (recoveryPane) recoveryPane.hidden = true;
  if (enabled) {
    setupPane.hidden = true;
    disablePane.hidden = false;
  } else {
    setupPane.hidden = false;
    disablePane.hidden = true;
    if (startBtn) startBtn.hidden = false;
    if (setupDetails) {
      setupDetails.hidden = !state.totpSetup;
      if (state.totpSetup) {
        byId('totp-secret-b32').textContent = state.totpSetup.secret_b32 || '';
        byId('totp-otpauth-uri').textContent = state.totpSetup.otpauth_uri || '';
      }
    }
  }
}

function openTotpDialog() {
  const dialog = byId('totp-dialog');
  if (!dialog) return;
  state.totpSetup = null;
  state.totpRecoveryCodes = [];
  setBanner('totp-banner', '');
  byId('totp-enable-code').value = '';
  byId('totp-disable-code').value = '';
  renderTotpDialog();
  dialog.returnValue = '';
  if (!dialog.open) {
    dialog.showModal();
  }
}

function initTotpHandlers() {
  const dialog = byId('totp-dialog');
  if (!dialog) return;

  byId('totp-open-btn').addEventListener('click', openTotpDialog);

  dialog.addEventListener('close', () => {
    dialog.returnValue = '';
    state.totpSetup = null;
    state.totpRecoveryCodes = [];
    byId('totp-secret-b32').textContent = '';
    byId('totp-otpauth-uri').textContent = '';
    byId('totp-recovery-codes-list').replaceChildren();
    byId('totp-enable-code').value = '';
    byId('totp-disable-code').value = '';
    byId('change-pw-current').value = '';
    byId('change-pw-new').value = '';
    setBanner('totp-banner', '');
    setBanner('change-pw-banner', '');
    flushDeferredToasts();
  });

  byId('change-password-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('change-pw-banner', '');
    const currentPassword = byId('change-pw-current').value;
    const newPassword = byId('change-pw-new').value;
    try {
      await apiRequest('/api/auth/password/change', {
        method: 'POST',
        body: {
          current_password: currentPassword,
          new_password: newPassword,
        },
      });
      byId('change-pw-current').value = '';
      byId('change-pw-new').value = '';
      setBanner(
        'change-pw-banner',
        state.lang === 'zh' ? '✓ 账号密码已成功更新。' : '✓ Account password updated successfully.',
        'ok',
      );
      showToast(state.lang === 'zh' ? '密码已更新' : 'Password updated.', 'ok');
    } catch (err) {
      setBanner('change-pw-banner', `✕ ${err.message}`, 'danger');
    }
  });

  byId('totp-start-setup-btn').addEventListener('click', async () => {
    setBanner('totp-banner', '');
    try {
      const res = await apiRequest('/api/auth/totp/setup', { method: 'POST' });
      state.totpSetup = {
        secret_b32: res.secret_b32 || '',
        otpauth_uri: res.otpauth_uri || '',
      };
      renderTotpDialog();
      byId('totp-enable-code').focus();
    } catch (err) {
      setBanner('totp-banner', err.message, 'danger');
    }
  });

  byId('totp-copy-secret-btn').addEventListener('click', () => {
    if (state.totpSetup && state.totpSetup.secret_b32) {
      copyText(state.totpSetup.secret_b32, t('totp.secretLabel'));
    }
  });

  byId('totp-copy-uri-btn').addEventListener('click', () => {
    if (state.totpSetup && state.totpSetup.otpauth_uri) {
      copyText(state.totpSetup.otpauth_uri, t('totp.uriLabel'));
    }
  });

  byId('totp-copy-recovery-btn').addEventListener('click', () => {
    if (state.totpRecoveryCodes.length > 0) {
      copyText(state.totpRecoveryCodes.join('\n'), t('totp.recoveryTitle'));
    }
  });

  byId('totp-enable-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('totp-banner', '');
    const code = byId('totp-enable-code').value.trim();
    if (!code) return;
    try {
      const res = await apiRequest('/api/auth/totp/enable', {
        method: 'POST',
        body: { code },
      });
      state.totpSetup = null;
      state.totpRecoveryCodes = Array.isArray(res.recovery_codes) ? res.recovery_codes : [];
      byId('totp-enable-code').value = '';
      await loadAuthStatus();
      renderTotpDialog();
      setBanner(
        'totp-banner',
        state.lang === 'zh'
          ? '✓ 两步验证已启用，请立即备份下方 8 个一次性恢复码。'
          : '✓ Two-factor authentication enabled. Save your 8 one-time recovery codes below.',
        'ok',
      );
    } catch (err) {
      setBanner('totp-banner', err.message, 'danger');
    }
  });

  byId('totp-disable-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('totp-banner', '');
    const code = byId('totp-disable-code').value.trim();
    if (!code) return;
    try {
      await apiRequest('/api/auth/totp/disable', {
        method: 'POST',
        body: { code },
      });
      byId('totp-disable-code').value = '';
      state.totpSetup = null;
      state.totpRecoveryCodes = [];
      await loadAuthStatus();
      renderTotpDialog();
      setBanner(
        'totp-banner',
        state.lang === 'zh' ? '✓ 已关闭账号两步验证。' : '✓ Two-factor authentication disabled.',
        'info',
      );
    } catch (err) {
      setBanner('totp-banner', err.message, 'danger');
    }
  });
}

// ============================================================================
// Real-Time Workspace WebSocket (/ws/workspace)
// ============================================================================

const WORKSPACE_WS_MAX_BACKOFF_MS = 15000;

function disconnectWorkspaceWebSocket(resetBackoff = true) {
  if (state.workspaceWsReconnectTimer) {
    window.clearTimeout(state.workspaceWsReconnectTimer);
    state.workspaceWsReconnectTimer = null;
  }
  if (state.workspaceWsPingTimer) {
    window.clearInterval(state.workspaceWsPingTimer);
    state.workspaceWsPingTimer = null;
  }
  if (resetBackoff) {
    state.workspaceWsReconnectAttempt = 0;
  }
  if (state.workspaceWs) {
    const oldWs = state.workspaceWs;
    state.workspaceWs = null;
    try {
      oldWs.close();
    } catch {
      // Ignore close error
    }
  }
  state.workspaceWsStatus = 'disconnected';
  renderHeaderAndRail();
}

async function verifySessionBeforeWsReconnect() {
  try {
    const resp = await fetch(`${window.location.origin}/api/auth/status`, {
      headers: { Accept: 'application/json' },
      credentials: 'same-origin',
    });
    if (resp.status === 401) {
      return false;
    }
    if (resp.ok) {
      const data = await resp.json();
      if (data && data.authenticated === false) {
        return false;
      }
    }
    return true;
  } catch {
    // Transient network error while server restarts; allow bounded backoff retry
    return true;
  }
}

function connectWorkspaceWebSocket() {
  if (!state.auth.authenticated) return;
  disconnectWorkspaceWebSocket(false);

  state.workspaceWsStatus = 'connecting';
  renderHeaderAndRail();

  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = new WebSocket(`${proto}//${window.location.host}/ws/workspace`);
  state.workspaceWs = ws;
  let wasOpened = false;

  ws.addEventListener('open', () => {
    if (state.workspaceWs !== ws) return;
    wasOpened = true;
    state.workspaceWsStatus = 'connected';
    state.workspaceWsReconnectAttempt = 0;
    renderHeaderAndRail();
    state.workspaceWsPingTimer = window.setInterval(() => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'ping' }));
      }
    }, 30000);
  });

  ws.addEventListener('message', (event) => {
    if (state.workspaceWs !== ws || typeof event.data !== 'string') return;
    let msg;
    try {
      msg = JSON.parse(event.data);
    } catch {
      return;
    }
    handleWorkspaceRealtimeEvent(msg);
  });

  ws.addEventListener('close', async (closeEvent) => {
    if (state.workspaceWs !== ws) return;
    state.workspaceWs = null;
    state.workspaceWsStatus = 'disconnected';
    if (state.workspaceWsPingTimer) {
      window.clearInterval(state.workspaceWsPingTimer);
      state.workspaceWsPingTimer = null;
    }
    renderHeaderAndRail();

    if (!state.auth.authenticated) {
      state.workspaceWsReconnectAttempt = 0;
      return;
    }

    // Stop retrying immediately if server closed for auth/policy or upgrade failed due to 401
    if (closeEvent.code === 4401 || closeEvent.code === 1008) {
      state.auth.authenticated = false;
      state.workspaceWsReconnectAttempt = 0;
      renderHeaderAndRail();
      openAuthDialog();
      return;
    }

    if (!wasOpened) {
      const stillAuthenticated = await verifySessionBeforeWsReconnect();
      if (!stillAuthenticated) {
        state.auth.authenticated = false;
        state.workspaceWsReconnectAttempt = 0;
        renderHeaderAndRail();
        openAuthDialog();
        return;
      }
    }

    if (!state.auth.authenticated || state.workspaceWs !== null) return;

    // Bounded exponential backoff: 1s -> 2s -> 4s -> 8s -> max 15s
    const delayMs = Math.min(
      WORKSPACE_WS_MAX_BACKOFF_MS,
      1000 * 2 ** state.workspaceWsReconnectAttempt,
    );
    state.workspaceWsReconnectAttempt = Math.min(state.workspaceWsReconnectAttempt + 1, 5);

    state.workspaceWsReconnectTimer = window.setTimeout(() => {
      state.workspaceWsReconnectTimer = null;
      if (state.auth.authenticated && state.workspaceWsStatus === 'disconnected') {
        connectWorkspaceWebSocket();
      }
    }, delayMs);
  });
}

function handleWorkspaceRealtimeEvent(ev) {
  switch (ev.type) {
    case 'presence_update':
      state.onlineUsers = Array.isArray(ev.online_users) ? ev.online_users : [];
      renderHeaderAndRail();
      renderPresenceList();
      renderDirectoryView();
      break;
    case 'typing': {
      const me = currentUser();
      if (me && ev.user_id === me.id) break;
      const ch = normalizeChannelSlug(ev.channel);
      const key = `${ch}:${ev.user_id}`;
      state.typingPeers.set(key, {
        channel: ch,
        displayName: ev.display_name || ev.user_id,
        expiresAt: Date.now() + 3200,
      });
      renderTypingIndicator();
      window.setTimeout(() => {
        const cur = state.typingPeers.get(key);
        if (cur && cur.expiresAt <= Date.now()) {
          state.typingPeers.delete(key);
          renderTypingIndicator();
        }
      }, 3400);
      break;
    }
    case 'channel_created':
    case 'channel_updated':
      loadChannels();
      break;
    case 'message_created': {
      const msg = ev.message || {};
      const evCh = normalizeChannelSlug(ev.channel || msg.channel || '');
      if (!evCh || evCh === state.selectedChannelKey) {
        loadMessages();
      } else {
        const prev = state.channelMessageCounts.get(evCh);
        if (typeof prev === 'number') {
          state.channelMessageCounts.set(evCh, prev + 1);
          renderMessengerView();
        }
      }
      if (state.activeThreadRootId) {
        loadThreadReplies(state.activeThreadRootId);
      }
      scheduleNotificationsRefresh();
      const me = currentUser();
      const fromSelf = Boolean(me && (msg.author_id === me.id || msg.author === me.email));
      if (!fromSelf && msg.body) {
        const sender = resolveUserName(msg.author_id || msg.author);
        const channelName = ev.channel || msg.channel || 'general';
        maybeSendDesktopNotification(
          state.lang === 'zh'
            ? `Workdeck · ${sender} (${channelName})`
            : `Workdeck · ${sender} in ${channelName}`,
          msg.body,
          `workdeck-msg-${msg.id || Date.now()}`,
          () => {
            state.selectedChannelKey = normalizeChannelSlug(channelName);
            state.messagesNextCursor = null;
            switchView('messenger');
            loadMessages({ reset: true });
          },
        );
      }
      break;
    }
    case 'message_updated':
    case 'reaction_updated': {
      const evCh = normalizeChannelSlug(ev.channel || (ev.message && ev.message.channel) || '');
      if (!evCh || evCh === state.selectedChannelKey) {
        loadMessages();
      }
      if (state.activeThreadRootId) {
        loadThreadReplies(state.activeThreadRootId);
      }
      break;
    }
    case 'message_read': {
      const msgId = ev.message_id;
      const readBy = Array.isArray(ev.read_by) ? ev.read_by : null;
      if (msgId && readBy) {
        let updated = false;
        for (const m of state.messages) {
          if (m.id === msgId) {
            m.read_by = readBy;
            updated = true;
          }
        }
        for (const r of state.threadReplies) {
          if (r.id === msgId) {
            r.read_by = readBy;
            updated = true;
          }
        }
        if (updated) {
          renderMessengerView();
        }
      }
      break;
    }
    case 'mail_received': {
      const me = currentUser();
      const recipients = Array.isArray(ev.recipient_user_ids) ? ev.recipient_user_ids : null;
      if (!recipients || !me || recipients.includes(me.id)) {
        loadMail();
        if (ev.subject) {
          maybeSendDesktopNotification(
            state.lang === 'zh'
              ? `Workdeck 新邮件 · ${ev.from_name || ev.from || ''}`
              : `Workdeck Mail · ${ev.from_name || ev.from || ''}`,
            ev.subject,
            `workdeck-mail-${ev.thread_id || Date.now()}`,
            () => {
              state.mailFolder = 'inbox';
              switchView('mail');
              loadMail();
            },
          );
        }
      }
      break;
    }
    case 'drive_updated':
      loadDrive();
      break;
    case 'infra_updated':
      if (isOperatorOrAdmin()) {
        loadInfraData();
      }
      break;
    case 'doc_updated':
      handleDocUpdatedEvent(ev);
      break;
    case 'workspace_restored': {
      const actor = resolveUserName(ev.restored_by);
      showToast(
        state.lang === 'zh'
          ? `工作区备份已由 ${actor} 恢复，正在同步最新状态...`
          : `Workspace snapshot restored by ${actor}. Syncing latest state...`,
        'warn',
      );
      if (state.selectedDocId) {
        setBanner(
          'doc-patch-banner',
          state.lang === 'zh'
            ? `↻ 工作区快照已由 ${actor} 恢复，当前文档已同步。`
            : `↻ Workspace restored by ${actor}; active document synchronized.`,
          'info',
        );
      }
      state.messagesNextCursor = null;
      state.activeThreadRootId = null;
      byId('thread-drawer').hidden = true;
      onAuthenticatedRefresh();
      break;
    }
    case 'task_updated':
      loadTasks();
      scheduleNotificationsRefresh();
      break;
    case 'approval_updated':
      loadApprovals();
      scheduleNotificationsRefresh();
      break;
    case 'calendar_updated':
      loadCalendarEvents();
      scheduleNotificationsRefresh();
      break;
    case 'mail_updated':
      loadMail();
      scheduleNotificationsRefresh();
      break;
    case 'assistant_reminder_due': {
      const me = currentUser();
      if (ev.owner && me && ev.owner !== me.id && ev.owner !== me.email) {
        break;
      }
      const rem = ev.reminder || {};
      const remTitle =
        rem.title || (state.lang === 'zh' ? '个人提醒已到期' : 'Personal reminder due');
      const dueStr = rem.due_at ? formatTimestamp(rem.due_at) : '';
      showToast(
        state.lang === 'zh'
          ? `⏰ 提醒到期：${remTitle}${dueStr ? ` (${dueStr})` : ''}`
          : `⏰ Reminder due: ${remTitle}${dueStr ? ` (${dueStr})` : ''}`,
        'warn',
      );
      if ('Notification' in window && window.Notification.permission === 'granted') {
        try {
          const n = new window.Notification(
            state.lang === 'zh' ? `Workdeck 提醒 · ${remTitle}` : `Workdeck Reminder · ${remTitle}`,
            {
              body: String(rem.notes || dueStr || remTitle).slice(0, 180),
              icon: '/icon.svg',
              tag: `workdeck-reminder-${rem.id || Date.now()}`,
            },
          );
          n.addEventListener('click', () => {
            window.focus();
            switchView('today');
            personalDesk?.openTab?.('briefing');
            n.close();
          });
        } catch {
          // Ignore platform Notification constructor errors
        }
      }
      personalDesk?.refreshIfActive?.();
      scheduleNotificationsRefresh();
      break;
    }
    case 'consent_updated': {
      Promise.all([loadConsents(), loadSops(), loadAudit(), loadSummary()]);
      scheduleNotificationsRefresh();
      if (ev.action === 'requested') {
        const prompt = ev.outcome && ev.outcome.prompt;
        const actionName = (prompt && prompt.action) || ev.panel_id || 'L2 action';
        const summary =
          (prompt && prompt.summary) ||
          (state.lang === 'zh'
            ? '需要人工审核并签发一次性 Ed25519 授权票据'
            : 'Human consent required to mint a single-use Ed25519 ticket');
        maybeSendDesktopNotification(
          state.lang === 'zh'
            ? `Workdeck L2 签批请求 · ${actionName}`
            : `Workdeck L2 Consent Required · ${actionName}`,
          summary,
          `workdeck-consent-${(prompt && (prompt.requestId || prompt.request_id)) || Date.now()}`,
          () => {
            selectApprovalTab('cordon');
            switchView('approvals');
          },
        );
      }
      break;
    }
    default:
      break;
  }
}

// ============================================================================
// Unified Owner-Scoped Notification Center (#notif-center-wrap)
// ============================================================================

function currentOwnerKey() {
  return state.auth.user?.id || state.auth.user?.email || '';
}

function resetNotifications() {
  state.notifFetchGen += 1;
  if (state.notifAbortController) {
    state.notifAbortController.abort();
    state.notifAbortController = null;
  }
  if (state.notifDebounceTimer) {
    window.clearTimeout(state.notifDebounceTimer);
    state.notifDebounceTimer = null;
  }
  state.notifications = null;
  state.notifOpen = false;
  const badge = byId('notif-bell-badge');
  if (badge) {
    badge.hidden = true;
    badge.textContent = '0';
  }
  const countPill = byId('notif-popover-count');
  if (countPill) countPill.textContent = '0';
  const chipsEl = byId('notif-summary-chips');
  if (chipsEl) chipsEl.replaceChildren();
  const listEl = byId('notif-popover-list');
  if (listEl) listEl.replaceChildren();
  const footerEl = byId('notif-popover-footer');
  if (footerEl) {
    footerEl.hidden = true;
    footerEl.textContent = '';
  }
  const pop = byId('notif-popover');
  if (pop) pop.hidden = true;
  const btn = byId('notif-bell-btn');
  if (btn) btn.setAttribute('aria-expanded', 'false');
}

function scheduleNotificationsRefresh() {
  if (!state.auth.authenticated) return;
  if (state.notifDebounceTimer) window.clearTimeout(state.notifDebounceTimer);
  state.notifDebounceTimer = window.setTimeout(() => {
    state.notifDebounceTimer = null;
    loadNotifications();
  }, 350);
}

async function loadNotifications() {
  if (!state.auth.authenticated) {
    resetNotifications();
    return;
  }
  const gen = ++state.notifFetchGen;
  const ownerSnapshot = currentOwnerKey();
  if (state.notifAbortController) {
    state.notifAbortController.abort();
  }
  const controller = new AbortController();
  state.notifAbortController = controller;
  try {
    const resp = await fetch(`${window.location.origin}/api/notifications`, {
      method: 'GET',
      credentials: 'same-origin',
      signal: controller.signal,
      headers: { Accept: 'application/json' },
    });
    if (gen !== state.notifFetchGen || !state.auth.authenticated || currentOwnerKey() !== ownerSnapshot) {
      return;
    }
    if (resp.status === 401) {
      state.auth.authenticated = false;
      state.landingAppliedForUser = null;
      disconnectWorkspaceWebSocket(true);
      resetNotifications();
      personalDesk?.reset();
      settingsCenter?.reset();
      openAuthDialog();
      return;
    }
    if (!resp.ok) return;
    const data = await resp.json();
    if (gen !== state.notifFetchGen || !state.auth.authenticated || currentOwnerKey() !== ownerSnapshot) {
      return;
    }
    state.notifications = data && typeof data === 'object' ? data : null;
    renderNotificationsCenter();
  } catch (err) {
    if (err && err.name === 'AbortError') return;
    // Keep last known badge gracefully on transient errors
  } finally {
    if (state.notifAbortController === controller) {
      state.notifAbortController = null;
    }
  }
}

function notificationKindMeta(kind) {
  switch (kind) {
    case 'approval':
      return { label: state.lang === 'zh' ? 'OA 审批' : 'Approval', dot: 'is-approval' };
    case 'agent_consent':
      return { label: state.lang === 'zh' ? '助理审批' : 'Agent Consent', dot: 'is-agent_consent' };
    case 'reminder':
      return { label: state.lang === 'zh' ? '提醒' : 'Reminder', dot: 'is-reminder' };
    case 'mail':
      return { label: state.lang === 'zh' ? '未读邮件' : 'Mail', dot: 'is-mail' };
    case 'mention':
      return { label: state.lang === 'zh' ? '提及' : 'Mention', dot: 'is-mention' };
    default:
      return { label: String(kind || 'info'), dot: '' };
  }
}

function navigateToNotification(item) {
  closeNotifPopover();
  const targetView = item?.target_view || '';
  if (!targetView || !VALID_VIEWS.includes(targetView)) {
    showToast(
      state.lang === 'zh' ? '对应内容已不可用或已移至其他视图' : 'Notification target is no longer available.',
      'info',
    );
    return;
  }
  if (targetView === 'approvals') {
    selectApprovalTab(item.kind === 'agent_consent' ? 'cordon' : 'oa');
    switchView('approvals');
    loadApprovals();
    return;
  }
  if (targetView === 'today') {
    switchView('today');
    if (item.kind === 'reminder') personalDesk?.openTab?.('briefing');
    else personalDesk?.openTab?.('assistant');
    return;
  }
  if (targetView === 'mail') {
    if (item.target_id) state.selectedMailId = item.target_id;
    state.mailFolder = 'inbox';
    switchView('mail');
    loadMail(item.target_id ? { searchAllForId: item.target_id } : undefined);
    return;
  }
  if (targetView === 'messenger') {
    const rawTarget = String(item.target_id || '').trim();
    if (rawTarget) {
      const channelToken = rawTarget.split(':')[0].trim();
      const matched = (state.channels || []).find(
        (ch) =>
          ch.id === channelToken ||
          ch.name === channelToken ||
          normalizeChannelSlug(ch.slug || ch.name || '') === normalizeChannelSlug(channelToken),
      );
      if (!matched) {
        showToast(
          state.lang === 'zh'
            ? '目标频道或提及消息已不可用'
            : 'Mention target channel or message is no longer available.',
          'info',
        );
        return;
      }
      state.selectedChannelKey = normalizeChannelSlug(matched.slug || matched.name || matched.id);
      state.messagesNextCursor = null;
    }
    switchView('messenger');
    loadMessages({ reset: true });
    return;
  }
  switchView(targetView);
}

function renderNotificationsCenter() {
  const feed = state.notifications;
  const total = Number(feed?.total_unread ?? 0) || 0;
  const badge = byId('notif-bell-badge');
  if (badge) {
    badge.hidden = total <= 0;
    badge.textContent = total > 99 ? '99+' : String(total);
  }
  const countPill = byId('notif-popover-count');
  if (countPill) countPill.textContent = String(total);

  const chipsEl = byId('notif-summary-chips');
  if (chipsEl) {
    const c = feed?.counts || {};
    const chipSpecs = [
      [state.lang === 'zh' ? '审批' : 'Approvals', Number(c.approvals || 0)],
      [state.lang === 'zh' ? '助理待审' : 'Consents', Number(c.agent_consents || 0)],
      [state.lang === 'zh' ? '提醒' : 'Reminders', Number(c.reminders || 0)],
      [state.lang === 'zh' ? '邮件' : 'Mail', Number(c.unread_mail || 0)],
      [state.lang === 'zh' ? '提及' : 'Mentions', Number(c.mentions || 0)],
    ].filter(([, n]) => n > 0);
    chipsEl.replaceChildren(
      ...chipSpecs.map(([lbl, n]) =>
        el('span', { className: 'badge-neutral tabular', text: `${lbl} ${n}` }),
      ),
    );
  }

  const listEl = byId('notif-popover-list');
  const footerEl = byId('notif-popover-footer');
  if (!listEl) return;
  const items = Array.isArray(feed?.items) ? feed.items : [];
  if (items.length === 0) {
    if (footerEl) {
      footerEl.hidden = true;
      footerEl.textContent = '';
    }
    listEl.replaceChildren(
      el('p', {
        className: 'notif-empty',
        text: state.lang === 'zh' ? '暂无未读通知，一切已就绪。' : 'All caught up — no unread notifications.',
      }),
    );
    return;
  }

  listEl.replaceChildren(
    ...items.map((item) => {
      const km = notificationKindMeta(item.kind);
      const dotCls = item.severity === 'urgent' ? 'notif-dot is-urgent' : `notif-dot ${km.dot}`;
      const timeStr = item.created_at
        ? new Date(item.created_at).toLocaleTimeString(state.lang === 'zh' ? 'zh-CN' : undefined, {
            hour: '2-digit',
            minute: '2-digit',
          })
        : '';
      return el(
        'button',
        {
          type: 'button',
          className: 'notif-item',
          onClick: () => navigateToNotification(item),
        },
        el('span', { className: dotCls, 'aria-hidden': 'true' }),
        el(
          'div',
          { className: 'notif-item-body' },
          el('span', { className: 'badge-neutral notif-item-chip', text: km.label }),
          el('span', { className: 'notif-item-title', text: item.title || km.label }),
          item.subtitle ? el('span', { className: 'notif-item-sub', text: item.subtitle }) : null,
        ),
        el('span', { className: 'notif-item-time tabular', text: timeStr || '' }),
      );
    }),
  );

  if (footerEl) {
    footerEl.hidden = false;
    footerEl.textContent =
      state.lang === 'zh'
        ? `共 ${total} 条未读 · 已显示 ${items.length} 条`
        : `Showing ${items.length} of ${total} unread`;
  }
}

function closeNotifPopover() {
  state.notifOpen = false;
  const pop = byId('notif-popover');
  const btn = byId('notif-bell-btn');
  if (pop) pop.hidden = true;
  if (btn) btn.setAttribute('aria-expanded', 'false');
}

function initNotificationsCenter() {
  const bell = byId('notif-bell-btn');
  const pop = byId('notif-popover');
  if (!bell || !pop) return;

  bell.addEventListener('click', () => {
    const next = !state.notifOpen;
    state.notifOpen = next;
    pop.hidden = !next;
    bell.setAttribute('aria-expanded', String(next));
    if (next) {
      loadNotifications();
      renderNotificationsCenter();
    }
  });
  byId('notif-close-btn')?.addEventListener('click', closeNotifPopover);
  byId('notif-refresh-btn')?.addEventListener('click', () => loadNotifications());
  document.addEventListener('click', (e) => {
    if (!state.notifOpen) return;
    const wrap = byId('notif-center-wrap');
    if (wrap && !wrap.contains(e.target)) closeNotifPopover();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && state.notifOpen) closeNotifPopover();
  });
}

// ============================================================================
// Global Bilingual Search & Quick-Action Command Palette (#search-dialog, ⌘K)
// ============================================================================

function getPaletteQuickActions(query = '') {
  const zh = state.lang === 'zh';
  const q = String(query || '').trim();
  const baseActions = [
    {
      id: 'act-today',
      title: zh ? '前往 #today · 个人助理与 OPC' : 'Go to #today · Personal Assistant & OPC',
      snippet: zh ? '流式多轮 AI 助理对话工作台' : 'Live streaming Agent Thread workbench',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'today assistant agent omlx 助理 今日 个人',
      run: () => switchView('today'),
    },
    {
      id: 'act-messenger',
      title: zh ? '前往团队消息 · Messenger' : 'Go to Messenger · Channels & DMs',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'messenger chat channel 消息 频道',
      run: () => switchView('messenger'),
    },
    {
      id: 'act-mail',
      title: zh ? '前往企业邮件 · Mail' : 'Go to Mail · Enterprise Inbox',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'mail email inbox 邮件 收件箱',
      run: () => switchView('mail'),
    },
    {
      id: 'act-docs',
      title: zh ? '前往文档与维基 · Docs' : 'Go to Docs & Wiki',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'docs wiki markdown 文档',
      run: () => switchView('docs'),
    },
    {
      id: 'act-drive',
      title: zh ? '前往团队云盘 · Drive' : 'Go to Team Drive',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'drive files folder 云盘 文件',
      run: () => switchView('drive'),
    },
    {
      id: 'act-tasks',
      title: zh ? '前往任务看板 · Tasks' : 'Go to Tasks & Kanban',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'tasks kanban 任务 看板',
      run: () => switchView('tasks'),
    },
    {
      id: 'act-approvals',
      title: zh ? '前往审批中心 · Approvals' : 'Go to Approvals & Cordon HITL',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'approvals oa cordon 审批 签批',
      run: () => switchView('approvals'),
    },
    {
      id: 'act-calendar',
      title: zh ? '前往日程与会议 · Calendar' : 'Go to Calendar & Video Meetings',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'calendar meeting video 日程 会议',
      run: () => switchView('calendar'),
    },
    {
      id: 'act-panels',
      title: zh ? '前往会议大屏与投屏 · Panels' : 'Go to Panels & Casting',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'panels cast 投屏 大屏',
      run: () => switchView('panels'),
    },
    {
      id: 'act-settings',
      title: zh ? '前往统一设置中心 · Settings' : 'Go to Settings Center',
      badge: zh ? '快捷跳转' : 'View',
      keywords: 'settings model api key 设置 模型',
      run: () => openSettings(),
    },
    {
      id: 'act-export-ics',
      title: zh ? '⬇ 导出全部日程 (.ics)' : '⬇ Export Calendar (.ics)',
      snippet: zh ? 'RFC 5545 标准日历文件下载' : 'Download RFC 5545 calendar feed',
      badge: zh ? '快捷操作' : 'Action',
      keywords: 'export ics calendar 导出 日历 日程',
      run: () => {
        const link = el('a', { href: '/api/calendar/export.ics', download: 'workdeck-calendar.ics' });
        link.click();
      },
    },
    {
      id: 'act-pilot-pack',
      title: zh ? '📜 打开 V4.0 试点证据包' : '📜 Open V4.0 Pilot Evidence Pack',
      snippet: zh ? '查看 Track B 0/217 状态并导出无密钥 JSON' : 'Inspect Track B 0/217 status & export zero-secret JSON',
      badge: zh ? '快捷操作' : 'Action',
      keywords: 'pilot evidence v4 track b 试点 证据包 宪章',
      run: () => {
        switchView('today');
        personalDesk?.openPilotEvidencePack?.();
      },
    },
  ];

  const lower = q.toLowerCase();
  const matched = q
    ? baseActions.filter(
        (a) =>
          a.title.toLowerCase().includes(lower) ||
          a.keywords.toLowerCase().includes(lower) ||
          (a.snippet && a.snippet.toLowerCase().includes(lower)),
      )
    : baseActions;

  if (q) {
    matched.unshift({
      id: 'act-ask-agent',
      title: zh ? `✨ 问流式助理：「${q}」` : `✨ Ask Streaming Agent: "${q}"`,
      snippet: zh
        ? '直接进入 #today 实时多轮对话并预填指令（可调用 10 个 L0 只读工具）'
        : 'Open #today live Agent Thread with this prompt ready (10 L0 tools)',
      badge: zh ? 'AI 助理' : 'Agent',
      isAgentAction: true,
      run: () => {
        switchView('today');
        personalDesk?.prefillContext?.({ suggestedInstruction: q });
      },
    });
  }

  return matched;
}

function openSearchDialog() {
  const dialog = byId('search-dialog');
  if (!dialog) return;
  dialog.returnValue = '';
  state.paletteActiveIndex = 0;
  if (!dialog.open) {
    dialog.showModal();
  }
  const input = byId('global-search-input');
  if (input) {
    input.focus();
    input.select();
  }
  renderSearchResults();
}

async function runGlobalSearch(query) {
  const clean = query.trim();
  const gen = ++state.searchFetchGen;
  if (!clean) {
    state.searchHits = [];
    state.paletteActiveIndex = 0;
    renderSearchResults();
    return;
  }
  try {
    const res = await apiRequest(`/api/search?q=${encodeURIComponent(clean)}&limit=25`);
    if (gen !== state.searchFetchGen) return;
    if ((byId('global-search-input')?.value.trim() || '') !== clean) return;
    state.searchHits = Array.isArray(res.hits) ? res.hits : [];
    state.paletteActiveIndex = 0;
    renderSearchResults(clean);
  } catch (err) {
    if (gen !== state.searchFetchGen) return;
    state.searchHits = [];
    state.paletteActiveIndex = 0;
    renderSearchResults(clean);
    byId('search-results-meta').textContent = `Search error: ${err.message}`;
  }
}

function executePaletteItem(item) {
  const dialog = byId('search-dialog');
  if (dialog && dialog.open) dialog.close('selected');
  if (item.kind === 'action') {
    item.action.run();
  } else if (item.kind === 'hit') {
    jumpToSearchHit(item.hit);
  }
}

function syncPaletteActiveHighlight() {
  const list = byId('search-results-list');
  const input = byId('global-search-input');
  if (!list) return;
  const btns = list.querySelectorAll('.search-hit-btn');
  let activeId = '';
  btns.forEach((btn, idx) => {
    const active = idx === state.paletteActiveIndex;
    btn.classList.toggle('is-active', active);
    btn.setAttribute('aria-selected', active ? 'true' : 'false');
    if (active) {
      activeId = btn.id || '';
      btn.scrollIntoView?.({ block: 'nearest' });
    }
  });
  if (input) {
    if (activeId) input.setAttribute('aria-activedescendant', activeId);
    else input.removeAttribute('aria-activedescendant');
  }
}

function jumpToSearchHit(hit) {
  const dialog = byId('search-dialog');
  if (dialog && dialog.open) dialog.close('selected');

  switch (hit.kind) {
    case 'message': {
      const match = /^\/channels\/([^#]+)/.exec(hit.uri || '');
      if (match) {
        state.selectedChannelKey = normalizeChannelSlug(match[1]);
        state.messagesNextCursor = null;
      }
      switchView('messenger');
      loadMessages({ reset: true });
      break;
    }
    case 'document':
      state.selectedDocId = hit.id;
      switchView('docs');
      renderDocsView();
      loadSelectedDocDetails();
      break;
    case 'task':
      state.highlightedTaskId = hit.id;
      switchView('tasks');
      renderTasksView();
      window.setTimeout(() => {
        state.highlightedTaskId = null;
        renderTasksView();
      }, 3500);
      break;
    case 'event':
      switchView('calendar');
      break;
    case 'user':
      switchView('directory');
      break;
    case 'panel':
      selectPanel(hit.id);
      switchView('panels');
      break;
    case 'mail':
      state.selectedMailId = hit.id;
      state.mailFolder = 'inbox';
      switchView('mail');
      loadMail({ searchAllForId: hit.id });
      break;
    case 'drive_file':
    case 'drive': {
      state.highlightedDriveFileId = hit.id;
      state.selectedDriveFolderId = '';
      switchView('drive');
      loadDrive();
      window.setTimeout(() => {
        state.highlightedDriveFileId = null;
        renderDriveView();
      }, 3500);
      break;
    }
    default:
      break;
  }
}

function renderSearchResults(query = '') {
  const meta = byId('search-results-meta');
  const list = byId('search-results-list');
  const q = query || byId('global-search-input').value.trim();

  const quickActions = getPaletteQuickActions(q);
  const hits = q ? state.searchHits : [];
  const paletteItems = [];
  const nodes = [];

  if (quickActions.length > 0) {
    nodes.push(
      el('li', {
        className: 'palette-group-label',
        role: 'presentation',
        text: state.lang === 'zh' ? '快捷操作与助理' : 'Quick Actions & Agent',
      }),
    );
    for (const act of quickActions) {
      const idx = paletteItems.length;
      paletteItems.push({ kind: 'action', action: act });
      nodes.push(
        el(
          'li',
          { role: 'none' },
          el(
            'button',
            {
              id: `palette-opt-${idx}`,
              type: 'button',
              role: 'option',
              'aria-selected': 'false',
              className: `search-hit-btn${act.isAgentAction ? ' is-agent-action' : ''}`,
              onClick: () => executePaletteItem({ kind: 'action', action: act }),
            },
            el(
              'div',
              { className: 'search-hit-top' },
              el('span', { className: 'search-hit-title', text: act.title }),
              el('span', { className: 'badge-neutral', text: act.badge }),
            ),
            act.snippet ? el('span', { className: 'search-hit-snippet', text: act.snippet }) : null,
          ),
        ),
      );
    }
  }

  const kindLabels = {
    message: state.lang === 'zh' ? '💬 消息' : '💬 Message',
    mail: state.lang === 'zh' ? '✉️ 邮件' : '✉️ Mail',
    document: state.lang === 'zh' ? '📄 文档' : '📄 Doc',
    drive_file: state.lang === 'zh' ? '📁 云盘' : '📁 Drive',
    task: state.lang === 'zh' ? '✅ 任务' : '✅ Task',
    event: state.lang === 'zh' ? '📅 会议' : '📅 Meeting',
    user: state.lang === 'zh' ? '👤 成员' : '👤 Person',
    panel: state.lang === 'zh' ? '📺 大屏' : '📺 Panel',
  };

  if (hits.length > 0) {
    nodes.push(
      el('li', {
        className: 'palette-group-label',
        role: 'presentation',
        text: state.lang === 'zh' ? '搜索结果' : 'Search Results',
      }),
    );
    for (const hit of hits) {
      const idx = paletteItems.length;
      paletteItems.push({ kind: 'hit', hit });
      nodes.push(
        el(
          'li',
          { role: 'none' },
          el(
            'button',
            {
              id: `palette-opt-${idx}`,
              type: 'button',
              role: 'option',
              'aria-selected': 'false',
              className: 'search-hit-btn',
              onClick: () => executePaletteItem({ kind: 'hit', hit }),
            },
            el(
              'div',
              { className: 'search-hit-top' },
              el('span', { className: 'search-hit-title', text: hit.title || hit.id }),
              el('span', { className: 'badge-neutral', text: kindLabels[hit.kind] || hit.kind }),
            ),
            hit.snippet ? el('span', { className: 'search-hit-snippet', text: hit.snippet }) : null,
          ),
        ),
      );
    }
  }

  state.paletteItems = paletteItems;
  if (paletteItems.length === 0) {
    state.paletteActiveIndex = -1;
  } else if (state.paletteActiveIndex < 0 || state.paletteActiveIndex >= paletteItems.length) {
    state.paletteActiveIndex = 0;
  }

  if (!q) {
    meta.textContent =
      state.lang === 'zh'
        ? `${quickActions.length} 个快捷操作 · 输入关键词检索全工作区或直接问助理`
        : `${quickActions.length} quick actions · Type to search workspace or ask the agent`;
  } else if (hits.length === 0) {
    meta.textContent = t('search.noHits');
  } else {
    meta.textContent =
      state.lang === 'zh'
        ? `找到 ${hits.length} 条结果 · ${quickActions.length} 个快捷操作`
        : `${hits.length} result${hits.length === 1 ? '' : 's'} · ${quickActions.length} quick action${quickActions.length === 1 ? '' : 's'}`;
  }

  list.replaceChildren(...nodes);
  syncPaletteActiveHighlight();
}

function initSearchDialog() {
  const dialog = byId('search-dialog');
  const input = byId('global-search-input');

  byId('open-search-btn').addEventListener('click', openSearchDialog);

  window.addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      openSearchDialog();
    }
  });

  input.addEventListener('input', () => {
    if (state.searchDebounceTimer) window.clearTimeout(state.searchDebounceTimer);
    state.searchFetchGen += 1;
    state.searchHits = [];
    state.paletteActiveIndex = 0;
    renderSearchResults(input.value.trim());
    state.searchDebounceTimer = window.setTimeout(() => {
      runGlobalSearch(input.value);
    }, 150);
  });

  input.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (state.paletteItems.length > 0) {
        state.paletteActiveIndex = (state.paletteActiveIndex + 1) % state.paletteItems.length;
        syncPaletteActiveHighlight();
      }
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (state.paletteItems.length > 0) {
        state.paletteActiveIndex =
          (state.paletteActiveIndex - 1 + state.paletteItems.length) % state.paletteItems.length;
        syncPaletteActiveHighlight();
      }
      return;
    }
    if (e.key === 'Enter' && state.paletteItems.length > 0) {
      e.preventDefault();
      const idx =
        state.paletteActiveIndex >= 0 && state.paletteActiveIndex < state.paletteItems.length
          ? state.paletteActiveIndex
          : 0;
      executePaletteItem(state.paletteItems[idx]);
    }
  });

  dialog.addEventListener('close', () => {
    dialog.returnValue = '';
    flushDeferredToasts();
  });
}

// ============================================================================
// Accessible Keyboard Shortcuts Dialog (#shortcuts-dialog) & Safari closedby Fallback
// ============================================================================

function isEditableTarget(target) {
  if (!(target instanceof Element)) return false;
  if (target.closest('input, textarea, select, [contenteditable]')) return true;
  return Boolean(target.isContentEditable);
}

function openShortcutsDialog() {
  const dialog = byId('shortcuts-dialog');
  if (!dialog) return;
  dialog.returnValue = '';
  if (!dialog.open) {
    dialog.showModal();
  }
}

function initShortcutsDialog() {
  const dialog = byId('shortcuts-dialog');
  if (!dialog) return;

  const trigger = byId('shortcuts-open-btn');
  if (trigger) {
    trigger.addEventListener('click', openShortcutsDialog);
  }

  window.addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'n') {
      if (e.isComposing || e.keyCode === 229) return;
      if (!state.auth.authenticated) return;
      e.preventDefault();
      if (dialog.open) dialog.close();
      switchView('today');
      personalDesk?.focusAssistant?.();
      return;
    }
    if (e.key !== '?' || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.isComposing || e.keyCode === 229) return;
    if (isEditableTarget(e.target)) return;
    if (anyModalDialogOpen()) {
      if (dialog.open) {
        e.preventDefault();
        dialog.close();
      }
      return;
    }
    e.preventDefault();
    openShortcutsDialog();
  });

  dialog.addEventListener('close', () => {
    dialog.returnValue = '';
    flushDeferredToasts();
  });
}

// Modern Web Guidance Safari fallback for <dialog closedby="any">
function initDialogLightDismissFallback() {
  if ('closedBy' in HTMLDialogElement.prototype) return;
  const outside = (e, dialog) => {
    const r = dialog.getBoundingClientRect();
    return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
  };
  for (const dialog of document.querySelectorAll('dialog[closedby="any"]')) {
    let pressedOutside = false;
    dialog.addEventListener('pointerdown', (e) => {
      pressedOutside = outside(e, dialog);
    });
    dialog.addEventListener('pointerup', (e) => {
      if (pressedOutside && outside(e, dialog)) dialog.close();
      pressedOutside = false;
    });
  }
}

// ============================================================================
// Installable PWA Service Worker & Offline Status Banner
// ============================================================================

function renderOfflineBanner() {
  const banner = byId('offline-status-banner');
  if (!banner) return;
  const offline = navigator.onLine === false;
  banner.hidden = !offline;
  banner.textContent = offline ? t('status.offlineBanner') : '';
}

function initPwaAndOfflineBanner() {
  renderOfflineBanner();
  window.addEventListener('online', () => {
    renderOfflineBanner();
    showToast(t('status.backOnline'), 'ok');
  });
  window.addEventListener('offline', renderOfflineBanner);

  const isEligibleOrigin =
    window.location.protocol === 'https:' ||
    window.location.hostname === '127.0.0.1' ||
    window.location.hostname === 'localhost';
  if ('serviceWorker' in navigator && isEligibleOrigin) {
    const registerSw = () => {
      navigator.serviceWorker.register('/sw.js', { scope: '/' }).catch(() => {
        // Gracefully ignore when /sw.js is unavailable or blocked by webview policy
      });
    };
    if (document.readyState === 'complete') {
      registerSw();
    } else {
      window.addEventListener('load', registerSw, { once: true });
    }
  }
}

// ============================================================================
// Native <dialog> L2 Human Consent Flow (#consent-dialog)
// ============================================================================

function openConsentDialog(rawPrompt) {
  const prompt = normalizePrompt(rawPrompt);
  if (!prompt || !prompt.requestId) return;

  const dialog = byId('consent-dialog');
  if (!dialog) return;

  state.activeConsentPrompt = prompt;
  byId('consent-dialog-summary').textContent = prompt.summary;
  byId('consent-action').textContent = prompt.action;
  byId('consent-request-id').textContent = prompt.requestId;
  byId('consent-principal').textContent = prompt.agentId
    ? `${prompt.principalId} (via ${prompt.agentId})`
    : prompt.principalId;
  byId('consent-expires').textContent = formatTimestamp(prompt.expiresAt);
  byId('consent-digest').textContent = prompt.paramsDigest || '—';
  byId('consent-params-preview').textContent = JSON.stringify(prompt.paramsPreview ?? {}, null, 2);

  dialog.returnValue = '';
  if (!dialog.open) {
    dialog.showModal();
  }
}

function initConsentDialog() {
  const dialog = byId('consent-dialog');
  if (!dialog) return;

  dialog.addEventListener('close', async () => {
    const choice = dialog.returnValue;
    dialog.returnValue = '';

    const prompt = state.activeConsentPrompt;
    state.activeConsentPrompt = null;

    flushDeferredToasts();

    if (!prompt || !prompt.requestId) return;

    if (choice === '') {
      showToast(
        state.lang === 'zh'
          ? `已关闭 ${prompt.action} 签批弹窗（请求保持待处理）`
          : `Dismissed L2 consent dialog for ${prompt.action} without approving.`,
        'warn',
      );
      return;
    }

    const approved = choice === 'approve';
    try {
      const result = await apiRequest(
        `/api/consents/${encodeURIComponent(prompt.requestId)}/resolve`,
        { method: 'POST', body: { approved } },
      );
      if (approved) {
        renderInvokeResultBox('ok', `✓ Approved & signed Ed25519 consent for ${prompt.action}`, result);
        showToast(
          state.lang === 'zh'
            ? `已签发 Ed25519 票据并执行 ${prompt.action}`
            : `Approved & executed ${prompt.action} via Ed25519 ticket.`,
          'ok',
        );
      } else {
        renderInvokeResultBox(
          'warn',
          `✕ Rejected L2 consent for ${prompt.action} (audited in SHA-256 chain)`,
          result || { approved: false, request_id: prompt.requestId },
        );
        showToast(
          state.lang === 'zh' ? `已拒绝 ${prompt.action} 并写入审计链` : `Rejected ${prompt.action}; denial audited.`,
          'warn',
        );
      }
      await Promise.all([
        loadConsents(),
        loadAudit(),
        loadPanels(),
        loadMessages(),
        loadSummary(),
        isOperatorOrAdmin() ? loadInfraData() : Promise.resolve(),
      ]);
    } catch (err) {
      renderInvokeResultBox('danger', `Consent resolution failed: ${err.message}`, err.data);
      showToast(`Consent resolution failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 1: MESSENGER (Channels, DMs, Presence, Reactions, Threads, Attachments)
// ============================================================================

async function loadChannels() {
  try {
    const data = await apiRequest('/api/channels');
    state.channels = extractList(data, ['channels', 'items']);
    let changedChannel = false;
    if (
      state.channels.length > 0 &&
      !state.channels.some((c) => normalizeChannelSlug(c.id) === state.selectedChannelKey)
    ) {
      state.selectedChannelKey = normalizeChannelSlug(state.channels[0].id);
      state.messagesNextCursor = null;
      changedChannel = true;
    }
    renderMessengerView();
    renderWebhookChannelSelect();
    renderMailForwardChannelSelect();
    if (changedChannel) {
      await loadMessages({ reset: true });
    }
  } catch (err) {
    showToast(`Failed to load channels: ${err.message}`, 'danger');
  }
}

async function loadMessages({ reset = false } = {}) {
  const reqChannel = state.selectedChannelKey || 'general';
  const activeCh = getActiveChannelObj();
  const wireCh = activeCh ? activeCh.id : reqChannel;
  try {
    const data = await apiRequest(
      `/api/messages?channel=${encodeURIComponent(wireCh)}&top_level_only=true&limit=${MESSAGE_PAGE_LIMIT}`,
    );
    if (state.selectedChannelKey !== reqChannel) return;
    const latest = extractList(data, ['messages', 'items']);
    const nextCursor = data && data.next_cursor ? String(data.next_cursor) : null;

    if (reset || state.messages.length <= MESSAGE_PAGE_LIMIT) {
      state.messages = latest;
      state.messagesNextCursor = nextCursor;
    } else {
      const latestIds = new Set(latest.map((m) => m.id));
      const preservedOlder = state.messages.filter(
        (m) => normalizeChannelSlug(m.channel) === reqChannel && !latestIds.has(m.id),
      );
      state.messages = [...preservedOlder, ...latest];
      if (!state.messagesNextCursor && nextCursor && preservedOlder.length === 0) {
        state.messagesNextCursor = nextCursor;
      }
    }
    state.channelMessageCounts.set(reqChannel, state.messages.length);
    renderMessengerView();
    renderHeaderAndRail();
    if (state.activeView === 'messenger') {
      markNewestChannelMessageRead();
    }
  } catch (err) {
    showToast(`Failed to load messages: ${err.message}`, 'danger');
  }
}

async function loadOlderMessages() {
  if (!state.messagesNextCursor || state.loadingOlderMessages) return;
  const reqChannel = state.selectedChannelKey || 'general';
  const activeCh = getActiveChannelObj();
  const wireCh = activeCh ? activeCh.id : reqChannel;
  const cursor = state.messagesNextCursor;
  const btn = byId('load-older-messages-btn');
  const stream = byId('messenger-stream');
  const prevScrollHeight = stream ? stream.scrollHeight : 0;
  const prevScrollTop = stream ? stream.scrollTop : 0;

  state.loadingOlderMessages = true;
  if (btn) {
    btn.disabled = true;
    btn.textContent = t('messenger.loadingOlder');
  }
  try {
    const data = await apiRequest(
      `/api/messages?channel=${encodeURIComponent(wireCh)}&top_level_only=true&before=${encodeURIComponent(cursor)}&limit=${MESSAGE_PAGE_LIMIT}`,
    );
    if (state.selectedChannelKey !== reqChannel) return;
    const older = extractList(data, ['messages', 'items']);
    const existingIds = new Set(state.messages.map((m) => m.id));
    const uniqueOlder = older.filter((m) => !existingIds.has(m.id));
    state.messages = [...uniqueOlder, ...state.messages];
    state.messagesNextCursor = data && data.next_cursor ? String(data.next_cursor) : null;
    state.channelMessageCounts.set(reqChannel, state.messages.length);
    renderMessengerView();
    renderHeaderAndRail();
    if (stream) {
      stream.scrollTop = Math.max(0, stream.scrollHeight - prevScrollHeight + prevScrollTop);
    }
  } catch (err) {
    showToast(`Failed to load older messages: ${err.message}`, 'danger');
  } finally {
    state.loadingOlderMessages = false;
    if (btn) {
      btn.disabled = false;
      btn.textContent = t('messenger.loadOlder');
    }
  }
}

async function loadThreadReplies(rootId) {
  if (!rootId) return;
  try {
    const data = await apiRequest(`/api/messages/${encodeURIComponent(rootId)}/replies`);
    state.threadReplies = extractList(data, ['replies', 'messages', 'items']);
    renderThreadDrawer();
  } catch (err) {
    showToast(`Failed to load thread replies: ${err.message}`, 'danger');
  }
}

function getChannelDisplayLabel(ch) {
  if (!ch) return '#general';
  if (ch.kind === 'direct') {
    const me = currentUser();
    const otherId = (ch.member_ids || []).find((id) => !me || id !== me.id);
    if (otherId) return `@ ${resolveUserName(otherId)}`;
    return ch.name || ch.id;
  }
  const prefix = ch.kind === 'private' ? '🔒 ' : '# ';
  return `${prefix}${String(ch.name || ch.id).replace(/^#+/, '')}`;
}

function channelWireKey(ch) {
  if (!ch) return state.selectedChannelKey;
  return ch.kind === 'direct' ? ch.id : ch.name || ch.id;
}

function getActiveChannelObj() {
  return (
    state.channels.find(
      (c) =>
        normalizeChannelSlug(c.id) === state.selectedChannelKey ||
        normalizeChannelSlug(c.name) === state.selectedChannelKey,
    ) || null
  );
}

function renderPresenceList() {
  byId('presence-count-badge').textContent = String(state.onlineUsers.length);
  const list = byId('presence-list');
  if (state.onlineUsers.length === 0) {
    list.replaceChildren(
      el('li', {
        className: 'muted-text',
        text: state.lang === 'zh' ? '等待实时在线状态...' : 'Waiting for live presence...',
      }),
    );
    return;
  }
  list.replaceChildren(
    ...state.onlineUsers.map((u) =>
      el(
        'li',
        { className: 'presence-item' },
        el('span', { className: 'presence-dot', 'aria-hidden': 'true' }),
        el('span', { text: u.display_name || u.user_id }),
      ),
    ),
  );
}

function renderTypingIndicator() {
  const bar = byId('typing-indicator-bar');
  const now = Date.now();
  const names = [];
  for (const [, info] of state.typingPeers.entries()) {
    if (info.channel === state.selectedChannelKey && info.expiresAt > now) {
      names.push(info.displayName);
    }
  }
  if (names.length === 0) {
    bar.hidden = true;
    bar.textContent = '';
  } else {
    bar.hidden = false;
    bar.textContent = `${names.join(', ')} ${t('messenger.typing')}`;
  }
}

function renderInteractiveCard(card) {
  const payload = card.payload || {};
  const kind = payload.kind || 'generic';
  const cardClass =
    kind === 'approval_request'
      ? 'wg-card wg-card-approval'
      : kind === 'sop_progress'
        ? 'wg-card wg-card-sop'
        : 'wg-card';

  const header = el(
    'div',
    { className: 'wg-card-header' },
    el('span', { className: 'wg-card-title', text: card.title || 'Interactive Card' }),
    kind === 'approval_request'
      ? renderRiskPill(payload.risk_tier || 'l2_human_consent')
      : el('span', { className: 'badge-neutral', text: kind }),
  );

  const metaItems = [];
  if (kind === 'approval_request') {
    metaItems.push(el('span', { className: 'mono', text: `Action: ${payload.action || '—'}` }));
    metaItems.push(el('span', { className: 'mono', text: `Principal: ${payload.principal_id || '—'}` }));
    if (payload.params_digest) {
      metaItems.push(el('span', { className: 'mono', text: `Digest: ${shortHash(payload.params_digest, 12)}` }));
    }
  } else if (kind === 'sop_progress') {
    metaItems.push(
      el('span', {
        className: 'tabular',
        text: `${payload.completed_steps ?? 0}/${payload.total_steps ?? 1} steps`,
      }),
    );
    if (payload.suspended_step) {
      metaItems.push(el('span', { className: 'risk-pill risk-l2', text: `Paused: ${payload.suspended_step}` }));
    }
  } else if (kind === 'agent_proposal') {
    metaItems.push(el('span', { className: 'mono', text: entityRefToUri(payload.target_doc) }));
  }

  const actionsRow = el('div', { className: 'wg-card-actions' });
  if (kind === 'approval_request') {
    const isOa = String(payload.action || '').startsWith('office.approval.');
    if (isOa) {
      actionsRow.appendChild(
        el('button', {
          type: 'button',
          className: 'btn btn-primary btn-xs',
          text: state.lang === 'zh' ? '前往 OA 审批中心处理' : 'Review in OA Approvals',
          onClick: () => {
            selectApprovalTab('oa');
            switchView('approvals');
          },
        }),
      );
    } else {
      const approvalId = (payload.approval_ref && payload.approval_ref.id) || card.card_id;
      const matchingConsent = state.consents.find(
        (c) => c.requestId === approvalId || c.action === payload.action,
      );
      actionsRow.appendChild(
        el('button', {
          type: 'button',
          className: 'btn btn-primary btn-xs',
          text: t('approvals.reviewSignBtn'),
          onClick: () => {
            if (matchingConsent) {
              openConsentDialog(matchingConsent);
            } else {
              selectApprovalTab('cordon');
              switchView('approvals');
            }
          },
        }),
      );
    }
  } else if (kind === 'sop_progress') {
    actionsRow.appendChild(
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-xs',
        text: state.lang === 'zh' ? '在 SOP 控制台查看' : 'Open in Living SOPs',
        onClick: () => switchView('copilot'),
      }),
    );
  } else if (kind === 'agent_proposal' && payload.target_doc) {
    actionsRow.appendChild(
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-xs',
        text: state.lang === 'zh' ? '打开文档' : 'Open Document',
        onClick: () => openEntityUri(entityRefToUri(payload.target_doc)),
      }),
    );
  }

  return el(
    'div',
    { className: cardClass },
    header,
    card.summary ? el('p', { className: 'muted-text', text: card.summary }) : null,
    metaItems.length > 0 ? el('div', { className: 'wg-card-meta' }, metaItems) : null,
    actionsRow.childNodes.length > 0 ? actionsRow : null,
  );
}

function renderMessageArticle(msg, isThreadReply = false) {
  const me = currentUser();
  const canDelete =
    !msg.deleted &&
    me &&
    (isAdminOrOwner() || msg.author_id === me.id || msg.author === me.email);

  const reactionMap = msg.reactions && typeof msg.reactions === 'object' ? msg.reactions : {};
  const reactionEmojis = Array.from(new Set([...QUICK_EMOJIS, ...Object.keys(reactionMap)]));

  const reactionPills = reactionEmojis.map((emoji) => {
    const users = Array.isArray(reactionMap[emoji]) ? reactionMap[emoji] : [];
    const reacted = Boolean(me && users.includes(me.id));
    return el('button', {
      type: 'button',
      className: `reaction-pill${reacted ? ' reacted' : ''}`,
      title: users.length > 0 ? users.map(resolveUserName).join(', ') : emoji,
      text: users.length > 0 ? `${emoji} ${users.length}` : emoji,
      onClick: async () => {
        try {
          await apiRequest(`/api/messages/${encodeURIComponent(msg.id)}/reactions`, {
            method: 'POST',
            body: { emoji },
          });
          await loadMessages();
          if (state.activeThreadRootId) await loadThreadReplies(state.activeThreadRootId);
        } catch (err) {
          showToast(`Reaction failed: ${err.message}`, 'danger');
        }
      },
    });
  });

  const attachments = Array.isArray(msg.attachments) ? msg.attachments : [];
  const attachmentsNode =
    attachments.length > 0
      ? el(
          'div',
          { className: 'message-attachments' },
          ...attachments.map((att) =>
            el('a', {
              className: 'attachment-chip',
              href: `/api/files/${encodeURIComponent(att.blob_id)}`,
              target: '_blank',
              rel: 'noopener noreferrer',
              text: `📎 ${att.filename} (${formatBytes(att.size_bytes)})`,
            }),
          ),
        )
      : null;

  const actionBtns = [];
  if (!isThreadReply) {
    const count = Number(msg.reply_count) || 0;
    actionBtns.push(
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-xs',
        text:
          count > 0
            ? `💬 ${count} ${t('messenger.repliesLabel')}`
            : `💬 ${t('messenger.replyAction')}`,
        onClick: () => openThreadDrawer(msg.id),
      }),
    );
  }
  if (canDelete) {
    actionBtns.push(
      el('button', {
        type: 'button',
        className: 'btn btn-danger-outline btn-xs',
        text: t('common.delete'),
        onClick: async () => {
          try {
            await apiRequest(`/api/messages/${encodeURIComponent(msg.id)}`, { method: 'DELETE' });
            await loadMessages();
            if (state.activeThreadRootId) await loadThreadReplies(state.activeThreadRootId);
          } catch (err) {
            showToast(`Delete failed: ${err.message}`, 'danger');
          }
        },
      }),
    );
  }

  const bodyEl = el('p', { className: 'message-body' });
  if (msg.deleted) {
    bodyEl.textContent = t('messenger.deletedMsg');
  } else {
    renderFormattedText(bodyEl, msg.body || '');
  }

  const readBy = Array.isArray(msg.read_by) ? msg.read_by : [];
  const readReceiptBadge =
    !msg.deleted && readBy.length > 0
      ? el('span', {
          className: 'read-receipt-badge tabular',
          title:
            state.lang === 'zh'
              ? `已读 (${readBy.length}): ${readBy.map(resolveUserName).join(', ')}`
              : `Read by (${readBy.length}): ${readBy.map(resolveUserName).join(', ')}`,
          text: `👁 ${readBy.length}`,
        })
      : null;

  return el(
    'article',
    { className: `message-item${msg.deleted ? ' is-deleted' : ''}` },
    el(
      'div',
      { className: 'message-meta' },
      el(
        'div',
        { className: 'message-meta-left' },
        el('span', { className: 'message-author', text: resolveUserName(msg.author_id || msg.author) }),
        el('span', { className: 'muted-text mono', text: msg.author || '' }),
        el('span', { className: 'muted-text tabular', text: formatTimestamp(msg.created_at) }),
      ),
      actionBtns.length > 0 ? el('div', { className: 'btn-group' }, actionBtns) : null,
    ),
    bodyEl,
    attachmentsNode,
    !msg.deleted && msg.card ? renderInteractiveCard(msg.card) : null,
    !msg.deleted
      ? el(
          'div',
          { className: 'message-footer' },
          el('div', { className: 'reaction-bar' }, reactionPills),
          readReceiptBadge,
        )
      : null,
  );
}

async function markNewestChannelMessageRead() {
  const me = currentUser();
  if (!me || !state.auth.authenticated) return;
  const channelMsgs = state.messages.filter(
    (m) => !m.deleted && normalizeChannelSlug(m.channel) === state.selectedChannelKey,
  );
  if (channelMsgs.length === 0) return;

  for (let i = channelMsgs.length - 1; i >= 0; i -= 1) {
    const m = channelMsgs[i];
    const readBy = Array.isArray(m.read_by) ? m.read_by : [];
    if (!readBy.includes(me.id) && !state.markingReadIds.has(m.id)) {
      state.markingReadIds.add(m.id);
      try {
        const res = await apiRequest(`/api/messages/${encodeURIComponent(m.id)}/read`, {
          method: 'POST',
        });
        if (res && Array.isArray(res.read_by)) {
          m.read_by = res.read_by;
          renderMessengerView();
        }
      } catch {
        // Ignore transient read receipt errors
      } finally {
        state.markingReadIds.delete(m.id);
      }
      break;
    }
  }
}

function renderPendingAttachments() {
  const bar = byId('pending-attachments-bar');
  if (state.pendingAttachments.length === 0) {
    bar.hidden = true;
    bar.replaceChildren();
    return;
  }
  bar.hidden = false;
  bar.replaceChildren(
    ...state.pendingAttachments.map((att, idx) =>
      el(
        'span',
        { className: 'attachment-chip' },
        el('span', { text: `📎 ${att.filename} (${formatBytes(att.size_bytes)})` }),
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-xs',
          text: '×',
          'aria-label': `Remove ${att.filename}`,
          onClick: () => {
            state.pendingAttachments.splice(idx, 1);
            renderPendingAttachments();
          },
        }),
      ),
    ),
  );
}

function openThreadDrawer(rootId) {
  state.activeThreadRootId = rootId;
  byId('thread-drawer').hidden = false;
  renderThreadDrawer();
  loadThreadReplies(rootId);
}

function renderThreadDrawer() {
  const drawer = byId('thread-drawer');
  if (!state.activeThreadRootId) {
    drawer.hidden = true;
    return;
  }
  const rootMsg = state.messages.find((m) => m.id === state.activeThreadRootId);
  byId('thread-root-meta').textContent = state.activeThreadRootId;

  const preview = byId('thread-root-preview');
  if (rootMsg) {
    const rootBodyEl = el('p', { className: 'message-body' });
    if (rootMsg.deleted) {
      rootBodyEl.textContent = t('messenger.deletedMsg');
    } else {
      renderFormattedText(rootBodyEl, rootMsg.body || '');
    }
    preview.replaceChildren(
      el('strong', { text: resolveUserName(rootMsg.author_id || rootMsg.author) }),
      rootBodyEl,
    );
  } else {
    preview.replaceChildren(el('span', { className: 'muted-text', text: '—' }));
  }

  const list = byId('thread-replies-list');
  if (state.threadReplies.length === 0) {
    list.replaceChildren(
      el('p', {
        className: 'muted-text',
        text: state.lang === 'zh' ? '暂无回复，成为第一个回复的人。' : 'No replies yet.',
      }),
    );
  } else {
    list.replaceChildren(...state.threadReplies.map((r) => renderMessageArticle(r, true)));
  }
}

function canEditChannel(ch) {
  if (!ch || ch.kind === 'direct') return false;
  if (isAdminOrOwner()) return true;
  const me = currentUser();
  return Boolean(me && (ch.created_by === me.id || ch.created_by === me.email));
}

function renderMessengerView() {
  const pubPriv = state.channels.filter((c) => c.kind !== 'direct');
  const dms = state.channels.filter((c) => c.kind === 'direct');

  const renderChannelRow = (ch) => {
    const slug = normalizeChannelSlug(ch.id);
    const isSelected = state.selectedChannelKey === slug;
    const knownCount = isSelected
      ? state.messages.filter((m) => normalizeChannelSlug(m.channel) === slug).length
      : state.channelMessageCounts.get(slug);
    const badgeText =
      knownCount === undefined
        ? null
        : isSelected && state.messagesNextCursor
          ? `${knownCount}+`
          : String(knownCount);
    return el(
      'li',
      null,
      el(
        'button',
        {
          type: 'button',
          className: 'channel-btn',
          'aria-current': isSelected ? 'true' : 'false',
          onClick: () => {
            if (state.selectedChannelKey === slug) return;
            state.selectedChannelKey = slug;
            state.activeThreadRootId = null;
            state.messagesNextCursor = null;
            state.messages = [];
            byId('thread-drawer').hidden = true;
            byId('edit-channel-form').hidden = true;
            renderMessengerView();
            loadMessages({ reset: true });
          },
        },
        el('span', { text: getChannelDisplayLabel(ch) }),
        badgeText !== null ? el('span', { className: 'badge-neutral tabular', text: badgeText }) : null,
      ),
    );
  };

  byId('channel-list').replaceChildren(...pubPriv.map(renderChannelRow));
  byId('dm-list').replaceChildren(
    ...(dms.length > 0
      ? dms.map(renderChannelRow)
      : [
          el('li', {
            className: 'muted-text',
            text: state.lang === 'zh' ? '暂无私信会话' : 'No direct messages yet',
          }),
        ]),
  );

  // DM member picker
  const me = currentUser();
  const dmSelect = byId('new-dm-member');
  const otherMembers = state.members.filter((m) => m.active && (!me || m.id !== me.id));
  dmSelect.replaceChildren(
    ...otherMembers.map((m) =>
      el('option', { value: m.id, text: `${m.display_name} (${m.email})` }),
    ),
  );

  renderPresenceList();
  renderTypingIndicator();

  const activeCh = getActiveChannelObj();
  byId('active-channel-heading').textContent = activeCh
    ? getChannelDisplayLabel(activeCh)
    : `# ${state.selectedChannelKey}`;
  byId('active-channel-topic').textContent = (activeCh && activeCh.topic) || '';
  byId('active-channel-kind-pill').textContent = (activeCh && activeCh.kind) || 'public';

  const editable = canEditChannel(activeCh);
  byId('edit-channel-btn').hidden = !editable;
  if (!editable) {
    byId('edit-channel-form').hidden = true;
  }

  const filtered = state.messages.filter(
    (m) => normalizeChannelSlug(m.channel) === state.selectedChannelKey,
  );

  const olderBar = byId('load-older-messages-bar');
  const olderBtn = byId('load-older-messages-btn');
  if (olderBar && olderBtn) {
    olderBar.hidden = !state.messagesNextCursor;
    olderBtn.disabled = state.loadingOlderMessages;
    olderBtn.textContent = state.loadingOlderMessages
      ? t('messenger.loadingOlder')
      : t('messenger.loadOlder');
  }

  const stream = byId('messenger-stream');
  if (filtered.length === 0) {
    stream.replaceChildren(el('p', { className: 'muted-text', text: t('messenger.emptyChannel') }));
  } else {
    stream.replaceChildren(...filtered.map((m) => renderMessageArticle(m, false)));
  }

  renderPendingAttachments();
  if (state.activeThreadRootId) renderThreadDrawer();
}

async function openDmWithUser(targetUserId) {
  try {
    const res = await apiRequest('/api/channels/dm', {
      method: 'POST',
      body: { target_user_id: targetUserId },
    });
    const ch = res.channel;
    await loadChannels();
    if (ch && ch.id) {
      state.selectedChannelKey = normalizeChannelSlug(ch.id);
      state.messagesNextCursor = null;
    }
    switchView('messenger');
    renderMessengerView();
    await loadMessages({ reset: true });
  } catch (err) {
    showToast(`Failed to open DM: ${err.message}`, 'danger');
  }
}

function initMessengerHandlers() {
  byId('messenger-refresh-btn').addEventListener('click', () => {
    Promise.all([loadChannels(), loadMessages({ reset: true })]);
  });

  byId('load-older-messages-btn').addEventListener('click', loadOlderMessages);

  byId('toggle-new-channel-btn').addEventListener('click', () => {
    const f = byId('new-channel-form');
    f.hidden = !f.hidden;
    if (!f.hidden) byId('new-channel-name').focus();
  });
  byId('cancel-new-channel-btn').addEventListener('click', () => {
    byId('new-channel-form').hidden = true;
  });

  byId('new-channel-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const name = byId('new-channel-name').value.trim();
    const topic = byId('new-channel-topic').value.trim();
    const kind = byId('new-channel-kind').value;
    if (!name) return;
    try {
      const res = await apiRequest('/api/channels', {
        method: 'POST',
        body: { name, topic, kind },
      });
      byId('new-channel-name').value = '';
      byId('new-channel-topic').value = '';
      byId('new-channel-form').hidden = true;
      await loadChannels();
      if (res && res.channel && res.channel.id) {
        state.selectedChannelKey = normalizeChannelSlug(res.channel.id);
        state.messagesNextCursor = null;
        renderMessengerView();
        await loadMessages({ reset: true });
      }
      showToast(`Channel '${name}' created.`, 'ok');
    } catch (err) {
      showToast(`Create channel failed: ${err.message}`, 'danger');
    }
  });

  byId('toggle-new-dm-btn').addEventListener('click', () => {
    byId('new-dm-form').hidden = !byId('new-dm-form').hidden;
  });
  byId('cancel-new-dm-btn').addEventListener('click', () => {
    byId('new-dm-form').hidden = true;
  });
  byId('new-dm-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const targetUserId = byId('new-dm-member').value;
    if (!targetUserId) return;
    byId('new-dm-form').hidden = true;
    await openDmWithUser(targetUserId);
  });

  byId('msg-file-input').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    e.target.value = '';
    if (!file) return;
    const statusEl = byId('composer-status');
    if (file.size > MAX_STREAM_UPLOAD_BYTES) {
      statusEl.textContent = '';
      showToast(t('messenger.uploadTooLarge'), 'danger');
      return;
    }
    statusEl.textContent =
      state.lang === 'zh'
        ? `正在流式上传 ${file.name} (${formatBytes(file.size)})...`
        : `Streaming upload ${file.name} (${formatBytes(file.size)})...`;
    try {
      const resp = await fetch(`${window.location.origin}/api/files/stream`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: {
          Accept: 'application/json',
          'X-Workdeck-Filename': encodeURIComponent(file.name),
          'Content-Type': file.type || 'application/octet-stream',
        },
        body: file,
      });
      const rawText = await resp.text();
      let res = null;
      if (rawText) {
        try {
          res = JSON.parse(rawText);
        } catch {
          res = { raw: rawText };
        }
      }
      if (!resp.ok) {
        if (resp.status === 401) {
          state.auth.authenticated = false;
          disconnectWorkspaceWebSocket(true);
          openAuthDialog();
        }
        const msg =
          (res && (res.error || res.message || res.detail)) ||
          `HTTP ${resp.status} ${resp.statusText}`;
        throw new Error(msg);
      }
      if (res && res.file) {
        state.pendingAttachments.push({
          blob_id: res.file.blob_id,
          filename: res.file.filename,
          content_type: res.file.content_type,
          size_bytes: res.file.size_bytes,
          sha256_hex: res.file.sha256_hex,
        });
        renderPendingAttachments();
        statusEl.textContent = state.lang === 'zh' ? '附件已就绪' : 'Attachment ready.';
      }
    } catch (err) {
      statusEl.textContent = '';
      showToast(`File upload failed: ${err.message}`, 'danger');
    }
  });

  byId('edit-channel-btn').addEventListener('click', () => {
    const activeCh = getActiveChannelObj();
    if (!canEditChannel(activeCh)) return;
    const form = byId('edit-channel-form');
    const opening = form.hidden;
    form.hidden = !opening;
    if (opening) {
      byId('edit-channel-name').value = String(activeCh.name || activeCh.id).replace(/^#+/, '');
      byId('edit-channel-topic').value = activeCh.topic || '';
      byId('edit-channel-name').focus();
    }
  });

  byId('cancel-edit-channel-btn').addEventListener('click', () => {
    byId('edit-channel-form').hidden = true;
  });

  byId('edit-channel-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const activeCh = getActiveChannelObj();
    if (!canEditChannel(activeCh)) return;
    const name = byId('edit-channel-name').value.trim();
    const topic = byId('edit-channel-topic').value.trim();
    if (!name) return;
    try {
      const res = await apiRequest(`/api/channels/${encodeURIComponent(activeCh.id)}`, {
        method: 'PATCH',
        body: { name, topic },
      });
      byId('edit-channel-form').hidden = true;
      await loadChannels();
      if (res && res.channel && res.channel.id) {
        state.selectedChannelKey = normalizeChannelSlug(res.channel.id);
        state.messagesNextCursor = null;
      }
      renderMessengerView();
      await loadMessages({ reset: true });
      showToast(t('messenger.channelUpdated'), 'ok');
    } catch (err) {
      showToast(`Update channel failed: ${err.message}`, 'danger');
    }
  });

  byId('composer-body').addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
      e.preventDefault();
      byId('message-composer-form').requestSubmit();
    }
  });

  byId('composer-body').addEventListener('input', () => {
    const now = Date.now();
    if (
      state.workspaceWs &&
      state.workspaceWs.readyState === WebSocket.OPEN &&
      now - state.lastTypingEmitAt > 2000
    ) {
      state.lastTypingEmitAt = now;
      const activeCh = getActiveChannelObj();
      const channelName = channelWireKey(activeCh);
      state.workspaceWs.send(JSON.stringify({ type: 'typing', channel: channelName }));
    }
  });

  byId('message-composer-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const bodyInput = byId('composer-body');
    const body = bodyInput.value.trim();
    if (!body && state.pendingAttachments.length === 0) return;

    const activeCh = getActiveChannelObj();
    const channelTarget = channelWireKey(activeCh);
    const statusEl = byId('composer-status');
    statusEl.textContent = state.lang === 'zh' ? '发送中...' : 'Sending...';

    try {
      await apiRequest('/api/messages', {
        method: 'POST',
        body: {
          channel: channelTarget,
          body: body || '(Attachment)',
          attachments: state.pendingAttachments,
        },
      });
      bodyInput.value = '';
      state.pendingAttachments = [];
      renderPendingAttachments();
      statusEl.textContent = '';
      await loadMessages();
    } catch (err) {
      statusEl.textContent = '';
      showToast(`Send failed: ${err.message}`, 'danger');
    }
  });

  byId('close-thread-btn').addEventListener('click', () => {
    state.activeThreadRootId = null;
    byId('thread-drawer').hidden = true;
  });

  byId('thread-reply-input').addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
      e.preventDefault();
      byId('thread-reply-form').requestSubmit();
    }
  });

  byId('thread-reply-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.activeThreadRootId) return;
    const input = byId('thread-reply-input');
    const body = input.value.trim();
    if (!body) return;
    const rootMsg = state.messages.find((m) => m.id === state.activeThreadRootId);
    const channelTarget = (rootMsg && rootMsg.channel) || state.selectedChannelKey;
    try {
      await apiRequest('/api/messages', {
        method: 'POST',
        body: {
          channel: channelTarget,
          body,
          thread_root_id: state.activeThreadRootId,
        },
      });
      input.value = '';
      await Promise.all([loadMessages(), loadThreadReplies(state.activeThreadRootId)]);
    } catch (err) {
      showToast(`Reply failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 2: DOCS & WIKI (Spaces, Atomic Block Patches, History, Comments, Graph)
// ============================================================================

async function handleDocUpdatedEvent(ev) {
  const docsView = byId('view-docs');
  const activeEl = document.activeElement;
  const activeInputInDocs = Boolean(
    docsView &&
      activeEl &&
      docsView.contains(activeEl) &&
      (activeEl.tagName === 'INPUT' || activeEl.tagName === 'TEXTAREA' || activeEl.tagName === 'SELECT'),
  );
  const eventDocId =
    (ev && ev.doc_id) ||
    (ev && ev.document && (ev.document.id || (ev.document.doc_ref && ev.document.doc_ref.id))) ||
    null;
  const isCurrentDoc = Boolean(eventDocId && eventDocId === state.selectedDocId);

  // Comment-only update on the currently selected doc: refresh comments/history without touching doc blocks
  if (ev && ev.action === 'comment_added' && isCurrentDoc) {
    await loadSelectedDocDetails();
    setBanner(
      'doc-patch-banner',
      state.lang === 'zh'
        ? '↻ 实时协作：收到新的文档评审评论。'
        : '↻ Live sync: New review comment added to this document.',
      'info',
    );
    return;
  }

  await loadDocs();

  if (isCurrentDoc) {
    const revSuffix = ev && ev.revision !== undefined ? ` (rev ${ev.revision})` : '';
    setBanner(
      'doc-patch-banner',
      state.lang === 'zh'
        ? `↻ 已实时同步文档更新${revSuffix}。`
        : `↻ Synced live document update${revSuffix}.`,
      'info',
    );
  }

  if (activeInputInDocs && activeEl && document.body.contains(activeEl) && document.activeElement !== activeEl) {
    activeEl.focus({ preventScroll: true });
  }
}

async function loadDocs() {
  try {
    const [spacesData, docsData] = await Promise.all([
      apiRequest('/api/docs/spaces'),
      apiRequest('/api/docs'),
    ]);
    state.docSpaces = extractList(spacesData, ['spaces', 'items']);
    state.docs = extractList(docsData, ['documents', 'docs', 'items']);
    if (!state.selectedDocId && state.docs.length > 0) {
      state.selectedDocId = docIdFromDoc(state.docs[0]);
    } else if (
      state.selectedDocId &&
      !state.docs.some((d) => docIdFromDoc(d) === state.selectedDocId)
    ) {
      state.selectedDocId = state.docs.length > 0 ? docIdFromDoc(state.docs[0]) : null;
    }
    renderDocsView();
    renderHeaderAndRail();
    if (state.selectedDocId) {
      await loadSelectedDocDetails();
    }
  } catch (err) {
    showToast(`Failed to load documents: ${err.message}`, 'danger');
  }
}

async function loadSelectedDocDetails() {
  const doc = state.docs.find((d) => docIdFromDoc(d) === state.selectedDocId);
  if (!doc) return;
  const docId = docIdFromDoc(doc);
  const uri = docUriFromDoc(doc);

  const [commentsRes, historyRes, linksRes] = await Promise.allSettled([
    apiRequest(`/api/docs/${encodeURIComponent(docId)}/comments`),
    apiRequest(`/api/docs/${encodeURIComponent(docId)}/history`),
    apiRequest(`/api/graph/backlinks?uri=${encodeURIComponent(uri)}`),
  ]);

  state.docComments =
    commentsRes.status === 'fulfilled' ? extractList(commentsRes.value, ['comments', 'items']) : [];
  state.docHistory =
    historyRes.status === 'fulfilled' ? extractList(historyRes.value, ['history', 'items']) : [];
  state.backlinks =
    linksRes.status === 'fulfilled'
      ? {
          uri,
          incoming: extractList(linksRes.value, ['incoming', 'incoming_refs', 'backlinks']),
          outgoing: extractList(linksRes.value, ['outgoing', 'outgoing_refs', 'references']),
        }
      : { uri, incoming: [], outgoing: [] };

  renderDocSecondaryPanels();
}

function openEntityUri(uri) {
  if (!uri) return;
  if (uri.startsWith('workgraph://document/')) {
    state.selectedDocId = uri.slice('workgraph://document/'.length);
    switchView('docs');
    renderDocsView();
    loadSelectedDocDetails();
    return;
  }
  if (uri.startsWith('workgraph://endpoint/')) {
    const id = uri.slice('workgraph://endpoint/'.length);
    const match = state.panels.find((p) => p.panel_id === id || p.endpoint_ref === uri);
    if (match) selectPanel(match.panel_id);
    switchView('panels');
    return;
  }
  if (uri.startsWith('workgraph://task/')) {
    state.highlightedTaskId = uri.slice('workgraph://task/'.length);
    switchView('tasks');
    renderTasksView();
    return;
  }
  if (uri.startsWith('workgraph://approval/')) {
    switchView('approvals');
    return;
  }
  if (uri.startsWith('workgraph://sop/') || uri.startsWith('workgraph://sop_run/')) {
    switchView('copilot');
  }
}

async function toggleChecklistBlock(doc, block, checked) {
  const docId = docIdFromDoc(doc);
  const author = (currentUser() && currentUser().email) || 'alice@example.com';
  setBanner('doc-patch-banner', `Applying atomic DocumentPatch (rev ${doc.revision})...`, 'info');
  try {
    await apiRequest(`/api/docs/${encodeURIComponent(docId)}/patch`, {
      method: 'POST',
      body: {
        expected_revision: doc.revision,
        author,
        summary: `${checked ? 'Check' : 'Uncheck'} checklist item ${block.id}`,
        ops: [{ op: 'toggle_checklist', block_id: block.id, checked }],
      },
    });
    setBanner('doc-patch-banner', `✓ Atomic patch applied to ${docId} (rev ${doc.revision + 1}).`, 'ok');
    await loadDocs();
  } catch (err) {
    setBanner('doc-patch-banner', `✕ Patch failed: ${err.message}`, 'danger');
    showToast(`DocumentPatch failed: ${err.message}`, 'danger');
    await loadDocs();
  }
}

function renderDocBlock(doc, block) {
  const kind = block.kind || {};
  switch (kind.type) {
    case 'heading': {
      const level = Math.min(3, Math.max(1, Number(kind.level) || 2));
      return el('div', {
        className: `doc-block-heading doc-block-h${level}`,
        text: kind.text || '',
      });
    }
    case 'paragraph':
      return el('p', { className: 'doc-block-paragraph', text: kind.text || '' });
    case 'checklist_item': {
      const checkbox = el('input', {
        type: 'checkbox',
        id: `chk-${docIdFromDoc(doc)}-${block.id}`,
        checked: Boolean(kind.checked),
      });
      checkbox.addEventListener('change', () => {
        toggleChecklistBlock(doc, block, checkbox.checked);
      });
      return el(
        'label',
        {
          className: `doc-block-checklist${kind.checked ? ' is-checked' : ''}`,
          for: checkbox.id,
        },
        checkbox,
        el('span', { className: 'checklist-text', text: kind.text || '' }),
      );
    }
    case 'code_fence':
      return el('pre', { className: 'code-block', text: kind.code || '' });
    case 'callout': {
      const tone = kind.tone || 'info';
      const toneClass =
        tone === 'critical'
          ? 'callout-critical'
          : tone === 'warning'
            ? 'callout-warning'
            : 'callout-info';
      const label = tone === 'critical' ? 'CAUTION' : tone === 'warning' ? 'WARNING' : 'NOTE';
      return el(
        'div',
        { className: `doc-block-callout ${toneClass}` },
        el('span', { className: 'callout-label', text: label }),
        el('p', { text: kind.text || '' }),
      );
    }
    case 'entity_embed': {
      const uri = entityRefToUri(kind.target);
      return el(
        'div',
        { className: 'doc-block-embed' },
        el(
          'div',
          null,
          el('strong', { text: kind.caption || 'Embedded Entity' }),
          el('div', { className: 'muted-text mono', text: uri }),
        ),
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-xs',
          text: state.lang === 'zh' ? '查看' : 'Inspect',
          onClick: () => openEntityUri(uri),
        }),
      );
    }
    default:
      return el('pre', { className: 'code-block', text: JSON.stringify(block, null, 2) });
  }
}

function renderDocSecondaryPanels() {
  // History tab content
  const histEl = byId('doc-history-container');
  if (state.docHistory.length === 0) {
    histEl.replaceChildren(el('p', { className: 'muted-text', text: t('docs.noHistory') }));
  } else {
    const revDesc = [...state.docHistory].sort((a, b) => (b.revision ?? 0) - (a.revision ?? 0));
    histEl.replaceChildren(
      ...revDesc.map((rev) =>
        el(
          'div',
          { className: 'revision-card' },
          el(
            'div',
            { className: 'message-meta' },
            el('span', { className: 'badge-neutral mono', text: `rev ${rev.revision}` }),
            el('span', { className: 'muted-text', text: `${rev.author} · ${formatTimestamp(rev.created_at)}` }),
          ),
          el('strong', { text: rev.summary || 'Update' }),
          rev.markdown_snapshot
            ? el('pre', { className: 'code-block', text: rev.markdown_snapshot })
            : null,
        ),
      ),
    );
  }

  // Comments
  byId('doc-comments-count').textContent = String(state.docComments.length);
  const commentsEl = byId('doc-comments-list');
  if (state.docComments.length === 0) {
    commentsEl.replaceChildren(el('p', { className: 'muted-text', text: t('docs.noComments') }));
  } else {
    commentsEl.replaceChildren(
      ...state.docComments.map((c) =>
        el(
          'div',
          { className: 'comment-card' },
          el(
            'div',
            { className: 'message-meta' },
            el('strong', { text: resolveUserName(c.author_id) }),
            el('span', { className: 'muted-text tabular', text: formatTimestamp(c.created_at) }),
          ),
          el('p', { text: c.body }),
        ),
      ),
    );
  }

  // Backlinks
  byId('backlinks-uri').textContent = state.backlinks.uri || '—';
  const renderRefList = (containerId, refs, emptyMsg) => {
    const ul = byId(containerId);
    if (!refs || refs.length === 0) {
      ul.replaceChildren(el('li', { className: 'muted-text', text: emptyMsg }));
      return;
    }
    ul.replaceChildren(
      ...refs.map((ref) => {
        const uri = entityRefToUri(ref);
        return el(
          'li',
          null,
          el(
            'button',
            {
              type: 'button',
              className: 'entity-link-btn',
              onClick: () => openEntityUri(uri),
            },
            el('span', { text: uri }),
            el('span', { 'aria-hidden': 'true', text: '→' }),
          ),
        );
      }),
    );
  };
  renderRefList(
    'backlinks-incoming',
    state.backlinks.incoming,
    state.lang === 'zh' ? '暂无入站反向链接' : 'No incoming backlinks.',
  );
  renderRefList(
    'backlinks-outgoing',
    state.backlinks.outgoing,
    state.lang === 'zh' ? '暂无出站实体引用' : 'No outgoing entity embeds.',
  );
}

function renderDocsView() {
  // Spaces
  const spacesUl = byId('doc-spaces-list');
  if (state.docSpaces.length === 0) {
    spacesUl.replaceChildren(
      el('li', { className: 'muted-text', text: state.lang === 'zh' ? '暂无文档空间' : 'No spaces yet.' }),
    );
  } else {
    spacesUl.replaceChildren(
      ...state.docSpaces.map((sp) =>
        el(
          'li',
          { className: 'space-item' },
          el('span', { className: 'space-name', text: `📁 ${sp.name}` }),
          sp.description ? el('span', { className: 'muted-text', text: sp.description }) : null,
        ),
      ),
    );
  }

  byId('docs-count-pill').textContent = String(state.docs.length);
  const listEl = byId('docs-list');
  if (state.docs.length === 0) {
    listEl.replaceChildren(
      el('p', {
        className: 'muted-text',
        text: state.lang === 'zh' ? '暂无文档，请在下方导入 Markdown。' : 'No documents yet.',
      }),
    );
  } else {
    listEl.replaceChildren(
      ...state.docs.map((doc) => {
        const id = docIdFromDoc(doc);
        return el(
          'button',
          {
            type: 'button',
            className: 'doc-list-btn',
            'aria-current': id === state.selectedDocId ? 'true' : 'false',
            onClick: () => {
              state.selectedDocId = id;
              setBanner('doc-patch-banner', '');
              renderDocsView();
              loadSelectedDocDetails();
            },
          },
          el('span', { className: 'doc-list-title', text: doc.title || id }),
          el('span', {
            className: 'doc-list-sub mono tabular',
            text: `${id} · rev ${doc.revision ?? 1} · ${(doc.blocks || []).length} blocks`,
          }),
        );
      }),
    );
  }

  const activeDoc = state.docs.find((d) => docIdFromDoc(d) === state.selectedDocId);
  const blocksEl = byId('doc-blocks-container');
  const previewEl = byId('doc-preview-container');
  const splitEl = byId('doc-split-container');
  const splitBlocksEl = byId('doc-split-blocks');
  const splitPreviewEl = byId('doc-split-preview');
  const rawEl = byId('doc-raw-markdown');
  const histEl = byId('doc-history-container');
  const addForm = byId('doc-add-block-form');
  const docOmlxBtn = byId('doc-action-to-omlx-btn');
  const docExportBtn = byId('doc-action-export-md-btn');

  for (const btn of document.querySelectorAll('[data-doc-tab]')) {
    btn.setAttribute('aria-pressed', btn.dataset.docTab === state.docViewTab ? 'true' : 'false');
  }

  if (!activeDoc) {
    byId('doc-viewer-title').textContent = t('docs.selectDoc');
    byId('doc-viewer-meta').textContent = 'workgraph://document/...';
    if (docOmlxBtn) docOmlxBtn.hidden = true;
    if (docExportBtn) docExportBtn.hidden = true;
    blocksEl.hidden = false;
    if (previewEl) previewEl.hidden = true;
    if (splitEl) splitEl.hidden = true;
    rawEl.hidden = true;
    histEl.hidden = true;
    addForm.hidden = true;
    blocksEl.replaceChildren(el('p', { className: 'muted-text', text: t('docs.selectDoc') }));
    return;
  }

  const activeDocId = docIdFromDoc(activeDoc);
  byId('doc-viewer-title').textContent = activeDoc.title || activeDocId;
  byId('doc-viewer-meta').textContent = `${docUriFromDoc(activeDoc)} · rev ${activeDoc.revision ?? 1}`;
  if (docOmlxBtn) docOmlxBtn.hidden = false;
  if (docExportBtn) {
    docExportBtn.hidden = false;
    docExportBtn.href = `/api/docs/${encodeURIComponent(activeDocId)}/export`;
    docExportBtn.download = `${activeDocId}.md`;
  }
  addForm.hidden = state.docViewTab !== 'blocks' && state.docViewTab !== 'split';

  blocksEl.hidden = state.docViewTab !== 'blocks';
  if (previewEl) previewEl.hidden = state.docViewTab !== 'preview';
  if (splitEl) splitEl.hidden = state.docViewTab !== 'split';
  rawEl.hidden = state.docViewTab !== 'raw';
  histEl.hidden = state.docViewTab !== 'history';

  const mdText = renderDocToMarkdown(activeDoc);
  const trFn = (zh, en) => (state.lang === 'zh' ? zh : en);
  if (state.docViewTab === 'raw') {
    rawEl.textContent = mdText;
  } else if (state.docViewTab === 'preview' && previewEl) {
    const nodes = renderSafeMarkdownNodes(mdText, { tr: trFn });
    previewEl.replaceChildren(
      ...(nodes.length > 0 ? nodes : [el('p', { className: 'muted-text', text: 'Empty document.' })]),
    );
  } else if (state.docViewTab === 'split' && splitBlocksEl && splitPreviewEl) {
    const blocks = Array.isArray(activeDoc.blocks) ? activeDoc.blocks : [];
    splitBlocksEl.replaceChildren(
      ...(blocks.length > 0
        ? blocks.map((b) => renderDocBlock(activeDoc, b))
        : [el('p', { className: 'muted-text', text: 'Empty document.' })]),
    );
    const nodes = renderSafeMarkdownNodes(mdText, { tr: trFn });
    splitPreviewEl.replaceChildren(
      ...(nodes.length > 0 ? nodes : [el('p', { className: 'muted-text', text: 'Empty document.' })]),
    );
  } else if (state.docViewTab === 'blocks') {
    const blocks = Array.isArray(activeDoc.blocks) ? activeDoc.blocks : [];
    blocksEl.replaceChildren(
      ...(blocks.length > 0
        ? blocks.map((b) => renderDocBlock(activeDoc, b))
        : [el('p', { className: 'muted-text', text: 'Empty document.' })]),
    );
  }

  renderDocSecondaryPanels();
}

function syncAddBlockExtraControl() {
  const type = byId('doc-block-type').value;
  const wrap = byId('doc-block-extra-wrap');
  const label = byId('doc-block-extra-label');
  const select = byId('doc-block-extra');

  if (type === 'heading') {
    wrap.hidden = false;
    label.textContent = state.lang === 'zh' ? '标题级别' : 'Level';
    select.replaceChildren(
      el('option', { value: '1', text: 'H1' }),
      el('option', { value: '2', selected: true, text: 'H2' }),
      el('option', { value: '3', text: 'H3' }),
    );
  } else if (type === 'callout') {
    wrap.hidden = false;
    label.textContent = state.lang === 'zh' ? '样式' : 'Tone';
    select.replaceChildren(
      el('option', { value: 'info', selected: true, text: 'NOTE (Info)' }),
      el('option', { value: 'warning', text: 'WARNING' }),
      el('option', { value: 'critical', text: 'CAUTION' }),
    );
  } else if (type === 'code_fence') {
    wrap.hidden = false;
    label.textContent = state.lang === 'zh' ? '语言' : 'Language';
    select.replaceChildren(
      el('option', { value: 'text', selected: true, text: 'text' }),
      el('option', { value: 'bash', text: 'bash' }),
      el('option', { value: 'json', text: 'json' }),
      el('option', { value: 'rust', text: 'rust' }),
    );
  } else {
    wrap.hidden = true;
  }
}

function initDocsHandlers() {
  byId('docs-refresh-btn').addEventListener('click', loadDocs);
  byId('backlinks-refresh-btn').addEventListener('click', loadSelectedDocDetails);
  byId('doc-action-to-omlx-btn')?.addEventListener('click', () => {
    const activeDoc = state.docs.find((d) => docIdFromDoc(d) === state.selectedDocId);
    if (!activeDoc) return;
    const docId = docIdFromDoc(activeDoc);
    const title = activeDoc.title || docId;
    const suggestedInstruction =
      state.lang === 'zh'
        ? `请结合文档「${title}」提炼关键结论、待核实问题，并起草下一版修订草案。`
        : `Review document "${title}", extract key points and open questions, and draft an updated revision.`;
    switchView('today');
    personalDesk?.prefillContext?.({
      docId,
      label: title,
      suggestedKind: 'draft_doc',
      suggestedInstruction,
    });
    showToast(
      state.lang === 'zh'
        ? `✨ 已将文档「${title}」填入助理对话`
        : `✨ Loaded document "${title}" into Agent Thread.`,
      'info',
    );
  });

  for (const btn of document.querySelectorAll('[data-doc-tab]')) {
    btn.addEventListener('click', () => {
      state.docViewTab = btn.dataset.docTab || 'blocks';
      renderDocsView();
    });
  }

  byId('toggle-new-space-btn').addEventListener('click', () => {
    const f = byId('new-space-form');
    f.hidden = !f.hidden;
    if (!f.hidden) byId('new-space-name').focus();
  });
  byId('cancel-new-space-btn').addEventListener('click', () => {
    byId('new-space-form').hidden = true;
  });
  byId('new-space-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const name = byId('new-space-name').value.trim();
    const description = byId('new-space-desc').value.trim();
    if (!name) return;
    try {
      await apiRequest('/api/docs/spaces', {
        method: 'POST',
        body: { name, description },
      });
      byId('new-space-name').value = '';
      byId('new-space-desc').value = '';
      byId('new-space-form').hidden = true;
      await loadDocs();
      showToast(`Created doc space '${name}'.`, 'ok');
    } catch (err) {
      showToast(`Failed to create doc space: ${err.message}`, 'danger');
    }
  });

  byId('doc-import-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const id = byId('doc-import-id').value.trim();
    const markdown = byId('doc-import-markdown').value;
    const statusEl = byId('doc-import-status');
    statusEl.textContent = 'Importing...';
    try {
      await apiRequest('/api/docs/import-markdown', {
        method: 'POST',
        body: { id, markdown },
      });
      state.selectedDocId = id;
      statusEl.textContent = `Imported ${id}.`;
      showToast(`Imported document '${id}'.`, 'ok');
      await loadDocs();
    } catch (err) {
      statusEl.textContent = `Error: ${err.message}`;
      showToast(`Markdown import failed: ${err.message}`, 'danger');
    }
  });

  byId('doc-block-type').addEventListener('change', syncAddBlockExtraControl);
  syncAddBlockExtraControl();

  byId('doc-add-block-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const doc = state.docs.find((d) => docIdFromDoc(d) === state.selectedDocId);
    const textInput = byId('doc-block-text');
    const text = textInput.value.trim();
    if (!doc || !text) return;

    const type = byId('doc-block-type').value;
    const extraVal = byId('doc-block-extra').value;
    let kind;
    if (type === 'heading') {
      kind = { type: 'heading', level: Number(extraVal) || 2, text };
    } else if (type === 'paragraph') {
      kind = { type: 'paragraph', text };
    } else if (type === 'code_fence') {
      kind = { type: 'code_fence', language: extraVal || 'text', code: text };
    } else if (type === 'callout') {
      kind = { type: 'callout', tone: extraVal || 'info', text };
    } else {
      kind = { type: 'checklist_item', checked: false, text };
    }

    const docId = docIdFromDoc(doc);
    const blocks = Array.isArray(doc.blocks) ? doc.blocks : [];
    const lastBlockId = blocks.length > 0 ? blocks[blocks.length - 1].id : null;
    const newBlockId = `blk-${Date.now().toString(36)}`;
    const author = (currentUser() && currentUser().email) || 'alice@example.com';

    try {
      await apiRequest(`/api/docs/${encodeURIComponent(docId)}/patch`, {
        method: 'POST',
        body: {
          expected_revision: doc.revision,
          author,
          summary: `Append ${type} block`,
          ops: [{ op: 'insert_after', after_block_id: lastBlockId, block: { id: newBlockId, kind } }],
        },
      });
      textInput.value = '';
      setBanner('doc-patch-banner', `✓ Appended ${type} block '${newBlockId}' atomically.`, 'ok');
      await loadDocs();
    } catch (err) {
      setBanner('doc-patch-banner', `✕ Patch failed: ${err.message}`, 'danger');
      showToast(`Patch failed: ${err.message}`, 'danger');
    }
  });

  byId('doc-comment-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.selectedDocId) return;
    const input = byId('doc-comment-input');
    const body = input.value.trim();
    if (!body) return;
    try {
      await apiRequest(`/api/docs/${encodeURIComponent(state.selectedDocId)}/comments`, {
        method: 'POST',
        body: { body },
      });
      input.value = '';
      await loadSelectedDocDetails();
      showToast(state.lang === 'zh' ? '评论已发布' : 'Comment posted.', 'ok');
    } catch (err) {
      showToast(`Comment failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 3: TASKS & KANBAN
// ============================================================================

async function loadTasks() {
  try {
    const data = await apiRequest('/api/tasks');
    state.tasks = extractList(data, ['tasks', 'items']);
    renderTasksView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load tasks: ${err.message}`, 'danger');
  }
}

function renderTaskPriorityPill(prio) {
  const map = {
    urgent: { cls: 'risk-l3', key: 'tasks.prioUrgent' },
    high: { cls: 'risk-l2', key: 'tasks.prioHigh' },
    medium: { cls: 'risk-l1', key: 'tasks.prioMedium' },
    low: { cls: 'badge-neutral', key: 'tasks.prioLow' },
  };
  const info = map[prio] || map.medium;
  return el('span', { className: `risk-pill ${info.cls}`, text: t(info.key) });
}

function populateTaskAssigneeDropdowns() {
  const filterSel = byId('task-filter-assignee');
  const createSel = byId('task-assignee-input');
  const prevFilter = state.taskFilterAssignee;
  const prevCreate = createSel.value;

  filterSel.replaceChildren(
    el('option', { value: '', text: t('common.all') }),
    ...state.members.map((m) =>
      el('option', { value: m.id, selected: m.id === prevFilter, text: m.display_name }),
    ),
  );

  createSel.replaceChildren(
    el('option', { value: '', text: t('tasks.unassigned') }),
    ...state.members
      .filter((m) => m.active)
      .map((m) =>
        el('option', { value: m.id, selected: m.id === prevCreate, text: m.display_name }),
      ),
  );
}

function renderTasksView() {
  populateTaskAssigneeDropdowns();

  const filtered = state.tasks.filter((tk) => {
    if (state.taskFilterPriority && tk.priority !== state.taskFilterPriority) return false;
    if (state.taskFilterAssignee && tk.assignee_id !== state.taskFilterAssignee) return false;
    return true;
  });

  for (const col of KANBAN_COLUMNS) {
    const colTasks = filtered.filter((tk) => tk.status === col);
    byId(`kanban-count-${col}`).textContent = String(colTasks.length);
    const container = byId(`kanban-col-${col}`);

    if (colTasks.length === 0) {
      container.replaceChildren(el('p', { className: 'muted-text', text: t('tasks.emptyCol') }));
      continue;
    }

    const colIdx = KANBAN_COLUMNS.indexOf(col);
    container.replaceChildren(
      ...colTasks.map((tk) => {
        const moveBtns = [];
        if (colIdx > 0) {
          const prevStatus = KANBAN_COLUMNS[colIdx - 1];
          moveBtns.push(
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              'aria-label': `Move ${tk.title} left`,
              text: '←',
              onClick: () => moveTaskStatus(tk.id, prevStatus),
            }),
          );
        }
        if (colIdx < KANBAN_COLUMNS.length - 1) {
          const nextStatus = KANBAN_COLUMNS[colIdx + 1];
          moveBtns.push(
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              'aria-label': `Move ${tk.title} right`,
              text: '→',
              onClick: () => moveTaskStatus(tk.id, nextStatus),
            }),
          );
        }

        const metaChips = [];
        if (tk.assignee_id) {
          metaChips.push(el('span', { className: 'badge-neutral', text: `👤 ${resolveUserName(tk.assignee_id)}` }));
        }
        if (tk.due_date) {
          metaChips.push(el('span', { className: 'badge-neutral tabular', text: `📅 ${tk.due_date}` }));
        }
        for (const lbl of tk.labels || []) {
          metaChips.push(el('span', { className: 'badge-neutral', text: lbl }));
        }

        const cardEl = el(
          'article',
          {
            className: `kanban-card task-card${state.highlightedTaskId === tk.id ? ' is-highlighted' : ''}`,
            draggable: 'true',
            dataset: { taskId: tk.id, taskStatus: tk.status },
            title: t('tasks.dragHint'),
          },
          el(
            'div',
            { className: 'task-card-top' },
            el(
              'div',
              { className: 'title-row' },
              el('span', { className: 'kanban-drag-grip', 'aria-hidden': 'true', text: '⋮⋮' }),
              el('span', { className: 'task-card-title', text: tk.title }),
            ),
            renderTaskPriorityPill(tk.priority),
          ),
          tk.description ? el('p', { className: 'muted-text', text: tk.description }) : null,
          metaChips.length > 0 ? el('div', { className: 'task-card-meta' }, metaChips) : null,
          el(
            'div',
            { className: 'task-card-actions' },
            el('div', { className: 'btn-group' }, moveBtns),
            el(
              'div',
              { className: 'btn-group' },
              el('button', {
                type: 'button',
                className: 'btn btn-omlx btn-xs',
                title: state.lang === 'zh' ? '交给助理拆解与跟进' : 'Ask Agent about this task',
                text: state.lang === 'zh' ? '✨ 交给助理' : '✨ Ask Agent',
                onClick: () => {
                  const dueNote = tk.due_date ? ` (due ${tk.due_date})` : '';
                  const suggestedInstruction =
                    state.lang === 'zh'
                      ? `请查看我的待办任务「${tk.title}」（状态：${tk.status}，优先级：${tk.priority || 'medium'}${tk.due_date ? `，截止 ${tk.due_date}` : ''}），调用只读工具核对相关邮件、文档和日程，给出拆解步骤与下一步建议。`
                      : `Review my task "${tk.title}" (status: ${tk.status}, priority: ${tk.priority || 'medium'}${dueNote}). Use L0 read tools to inspect related mail, docs, and calendar events, then suggest concrete next steps.`;
                  switchView('today');
                  personalDesk?.prefillContext?.({
                    taskId: tk.id,
                    label: tk.title,
                    suggestedKind: 'daily_briefing',
                    suggestedInstruction,
                  });
                  showToast(
                    state.lang === 'zh'
                      ? `✨ 已将任务「${tk.title}」填入助理对话`
                      : `✨ Loaded task "${tk.title}" into Agent Thread.`,
                    'info',
                  );
                },
              }),
              el('button', {
                type: 'button',
                className: 'btn btn-danger-outline btn-xs',
                text: t('common.delete'),
                onClick: () => deleteTask(tk.id),
              }),
            ),
          ),
        );

        cardEl.addEventListener('dragstart', (event) => {
          state.draggingTaskId = tk.id;
          cardEl.classList.add('is-dragging');
          if (event.dataTransfer) {
            event.dataTransfer.effectAllowed = 'move';
            event.dataTransfer.setData('text/plain', tk.id);
          }
        });

        cardEl.addEventListener('dragend', () => {
          state.draggingTaskId = null;
          cardEl.classList.remove('is-dragging');
          for (const dropCol of document.querySelectorAll('.kanban-column.drop-target-active')) {
            dropCol.classList.remove('drop-target-active');
          }
        });

        return cardEl;
      }),
    );
  }
}

async function moveTaskStatus(taskId, status) {
  const existing = state.tasks.find((item) => item.id === taskId);
  try {
    await apiRequest(`/api/tasks/${encodeURIComponent(taskId)}`, {
      method: 'PATCH',
      body: { status },
    });
    await loadTasks();
    if (existing) {
      announceToScreenReader(
        state.lang === 'zh'
          ? `已将任务「${existing.title}」移动至 ${status}`
          : `Moved task "${existing.title}" to ${status}.`,
      );
    }
  } catch (err) {
    showToast(`Failed to update task: ${err.message}`, 'danger');
  }
}

async function deleteTask(taskId) {
  try {
    await apiRequest(`/api/tasks/${encodeURIComponent(taskId)}`, { method: 'DELETE' });
    await loadTasks();
    showToast(state.lang === 'zh' ? '任务已删除' : 'Task deleted.', 'info');
  } catch (err) {
    showToast(`Failed to delete task: ${err.message}`, 'danger');
  }
}

function initTasksHandlers() {
  byId('tasks-refresh-btn').addEventListener('click', loadTasks);

  for (const colEl of document.querySelectorAll('.kanban-column')) {
    colEl.addEventListener('dragover', (event) => {
      const hasTask =
        Boolean(state.draggingTaskId) ||
        Boolean(event.dataTransfer && event.dataTransfer.types.includes('text/plain'));
      if (!hasTask) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = 'move';
      colEl.classList.add('drop-target-active');
    });

    colEl.addEventListener('dragleave', (event) => {
      if (!colEl.contains(event.relatedTarget)) {
        colEl.classList.remove('drop-target-active');
      }
    });

    colEl.addEventListener('drop', (event) => {
      event.preventDefault();
      for (const dropCol of document.querySelectorAll('.kanban-column.drop-target-active')) {
        dropCol.classList.remove('drop-target-active');
      }
      const droppedId =
        (event.dataTransfer && event.dataTransfer.getData('text/plain')) || state.draggingTaskId;
      const targetStatus = colEl.dataset.colStatus;
      state.draggingTaskId = null;
      if (!droppedId || !KANBAN_COLUMNS.includes(targetStatus)) return;
      const task = state.tasks.find((item) => item.id === droppedId);
      if (task && task.status !== targetStatus) {
        moveTaskStatus(droppedId, targetStatus);
      }
    });
  }
  byId('task-filter-priority').addEventListener('change', (e) => {
    state.taskFilterPriority = e.target.value;
    renderTasksView();
  });
  byId('task-filter-assignee').addEventListener('change', (e) => {
    state.taskFilterAssignee = e.target.value;
    renderTasksView();
  });

  byId('new-task-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const title = byId('task-title-input').value.trim();
    if (!title) return;
    try {
      await apiRequest('/api/tasks', {
        method: 'POST',
        body: {
          title,
          priority: byId('task-priority-input').value,
          assignee_id: byId('task-assignee-input').value || null,
          due_date: byId('task-due-input').value || null,
          status: byId('task-status-input').value,
        },
      });
      byId('task-title-input').value = '';
      byId('task-due-input').value = '';
      await loadTasks();
      showToast(state.lang === 'zh' ? `已创建任务「${title}」` : `Created task '${title}'.`, 'ok');
    } catch (err) {
      showToast(`Create task failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 4: APPROVALS CENTER (OA Multi-Stage + Cordon L2 Ed25519 HITL)
// ============================================================================

function selectApprovalTab(tab) {
  state.approvalTab = tab === 'cordon' ? 'cordon' : 'oa';
  for (const btn of document.querySelectorAll('[data-approval-tab]')) {
    btn.setAttribute('aria-pressed', btn.dataset.approvalTab === state.approvalTab ? 'true' : 'false');
  }
  byId('approvals-pane-oa').hidden = state.approvalTab !== 'oa';
  byId('approvals-pane-cordon').hidden = state.approvalTab !== 'cordon';
}

async function loadApprovals() {
  try {
    const [tplData, listData] = await Promise.all([
      apiRequest('/api/approvals/templates'),
      apiRequest('/api/approvals'),
    ]);
    state.approvalTemplates = extractList(tplData, ['templates', 'items']);
    state.approvals = extractList(listData, ['approvals', 'items']);
    renderApprovalsView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load OA approvals: ${err.message}`, 'danger');
  }
}

async function loadConsents() {
  try {
    const data = await apiRequest('/api/consents');
    state.consents = extractList(data, ['pending', 'consents', 'items'])
      .map(normalizePrompt)
      .filter(Boolean);
    renderApprovalsView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load pending consents: ${err.message}`, 'danger');
  }
}

function renderOaTemplateFormFields() {
  const select = byId('oa-template-select');
  const tplId = select.value;
  const tpl = state.approvalTemplates.find((item) => item.id === tplId) || state.approvalTemplates[0];
  byId('oa-template-desc').textContent = tpl ? tpl.description : '';

  const fieldsBox = byId('oa-dynamic-fields');
  if (!tpl || !Array.isArray(tpl.fields)) {
    fieldsBox.replaceChildren();
    return;
  }

  fieldsBox.replaceChildren(
    ...tpl.fields.map((key) =>
      el(
        'div',
        { className: 'field' },
        el('label', { for: `oa-field-${key}`, text: key.replace(/_/g, ' ') }),
        el('input', {
          id: `oa-field-${key}`,
          type: 'text',
          dataset: { oaFieldKey: key },
          autocomplete: 'off',
          required: true,
        }),
      ),
    ),
  );
}

function renderApprovalsView() {
  selectApprovalTab(state.approvalTab);

  // Template selector (preserve current selection if still valid)
  const tplSelect = byId('oa-template-select');
  const prevTpl = tplSelect.value;
  if (state.approvalTemplates.length > 0 && tplSelect.options.length !== state.approvalTemplates.length) {
    tplSelect.replaceChildren(
      ...state.approvalTemplates.map((tpl) =>
        el('option', {
          value: tpl.id,
          selected: tpl.id === prevTpl,
          text: tpl.name,
        }),
      ),
    );
    renderOaTemplateFormFields();
  }

  // Stage approver dropdowns
  const activeMembers = state.members.filter((m) => m.active);
  const s1 = byId('oa-stage1-approver');
  const s2 = byId('oa-stage2-approver');
  const prevS1 = s1.value;
  const prevS2 = s2.value;

  s1.replaceChildren(
    ...activeMembers.map((m) =>
      el('option', {
        value: m.id,
        selected: prevS1 ? m.id === prevS1 : m.role === 'operator' || m.role === 'admin',
        text: `${m.display_name} (${m.role})`,
      }),
    ),
  );
  s2.replaceChildren(
    el('option', { value: '', text: t('approvals.noneOptional') }),
    ...activeMembers.map((m) =>
      el('option', {
        value: m.id,
        selected: m.id === prevS2,
        text: `${m.display_name} (${m.role})`,
      }),
    ),
  );

  // OA Approvals List
  const filtered = state.approvals.filter(
    (a) => !state.approvalStatusFilter || a.status === state.approvalStatusFilter,
  );
  const oaList = byId('oa-approvals-list');
  if (filtered.length === 0) {
    oaList.replaceChildren(el('p', { className: 'muted-text', text: t('approvals.emptyOa') }));
  } else {
    const me = currentUser();
    const statusTone = {
      pending: 'status-warn',
      approved: 'status-ok',
      rejected: 'status-danger',
      cancelled: 'status-neutral',
    };
    const statusLabelKey = {
      pending: 'approvals.statusPending',
      approved: 'approvals.statusApproved',
      rejected: 'approvals.statusRejected',
      cancelled: 'approvals.statusCancelled',
    };

    oaList.replaceChildren(
      ...filtered.map((app) => {
        const fieldEntries = Object.entries(app.fields || {});
        const stages = Array.isArray(app.stages) ? app.stages : [];
        const activeStage = stages[app.current_stage];
        const canDecide =
          app.status === 'pending' &&
          me &&
          activeStage &&
          (isAdminOrOwner() || activeStage.approver_id === me.id || activeStage.approver_id === me.email);
        const canWithdraw =
          app.status === 'pending' &&
          me &&
          (isAdminOrOwner() || app.requester_id === me.id || app.requester_id === me.email);

        const commentInput = el('input', {
          type: 'text',
          placeholder: t('approvals.commentPlaceholder'),
          'aria-label': `Decision comment for ${app.title}`,
        });

        return el(
          'article',
          { className: 'approval-card' },
          el(
            'div',
            { className: 'approval-card-header' },
            el(
              'div',
              { className: 'title-row' },
              el('strong', { text: app.title }),
              el('span', { className: 'badge-neutral', text: app.category }),
            ),
            el('span', {
              className: `status-pill ${statusTone[app.status] || 'status-neutral'}`,
              text: t(statusLabelKey[app.status] || 'approvals.statusPending'),
            }),
          ),
          el('div', {
            className: 'muted-text',
            text: `${resolveUserName(app.requester_id)} · ${formatTimestamp(app.created_at)} · ${app.id}`,
          }),
          fieldEntries.length > 0
            ? el(
                'div',
                { className: 'approval-fields-grid' },
                ...fieldEntries.map(([k, v]) =>
                  el(
                    'div',
                    { className: 'kv-item' },
                    el('span', { className: 'kv-key', text: k.replace(/_/g, ' ') }),
                    el('span', { text: String(v) }),
                  ),
                ),
              )
            : null,
          el(
            'div',
            { className: 'stage-stepper' },
            ...stages.map((st, idx) => {
              const cls =
                st.status === 'approved'
                  ? 'stage-approved'
                  : st.status === 'rejected'
                    ? 'stage-rejected'
                    : app.status === 'pending' && idx === app.current_stage
                      ? 'stage-active'
                      : '';
              const icon =
                st.status === 'approved'
                  ? '✓'
                  : st.status === 'rejected'
                    ? '✕'
                    : st.status === 'skipped'
                      ? '⊘'
                      : '⏳';
              return el(
                'div',
                { className: `stage-step ${cls}` },
                el('strong', { text: `${icon} ${idx + 1}. ${st.label}` }),
                el('span', { text: resolveUserName(st.approver_id) }),
                st.comment ? el('span', { className: 'muted-text', text: `"${st.comment}"` }) : null,
                st.decided_at
                  ? el('span', { className: 'muted-text tabular', text: formatTimestamp(st.decided_at) })
                  : null,
              );
            }),
          ),
          canDecide || canWithdraw
            ? el(
                'div',
                { className: 'approval-decide-bar' },
                canDecide ? commentInput : null,
                canDecide
                  ? el('button', {
                      type: 'button',
                      className: 'btn btn-primary btn-xs',
                      text: t('approvals.approveBtn'),
                      onClick: () => decideApproval(app.id, true, commentInput.value.trim()),
                    })
                  : null,
                canDecide
                  ? el('button', {
                      type: 'button',
                      className: 'btn btn-danger-outline btn-xs',
                      text: t('approvals.rejectBtn'),
                      onClick: () => decideApproval(app.id, false, commentInput.value.trim()),
                    })
                  : null,
                canWithdraw
                  ? el('button', {
                      type: 'button',
                      className: 'btn btn-secondary btn-xs',
                      text: t('approvals.withdrawBtn'),
                      onClick: () => cancelApproval(app.id),
                    })
                  : null,
              )
            : null,
        );
      }),
    );
  }

  // Cordon L2 Pending Consents Pane
  byId('approvals-cordon-count').textContent = String(state.consents.length);
  const cordonEl = byId('approvals-cordon-list');
  if (state.consents.length === 0) {
    cordonEl.replaceChildren(el('p', { className: 'muted-text', text: t('approvals.emptyCordon') }));
  } else {
    cordonEl.replaceChildren(
      ...state.consents.map((prompt) =>
        el(
          'div',
          { className: 'consent-mini-card' },
          el('span', { className: 'consent-mini-title mono', text: prompt.action }),
          el('span', { text: prompt.summary }),
          el('span', { className: 'mono', text: `Principal: ${prompt.principalId}` }),
          el('span', { className: 'mono', text: `Digest: ${shortHash(prompt.paramsDigest, 16)}` }),
          el('button', {
            type: 'button',
            className: 'btn btn-primary btn-sm',
            text: t('approvals.reviewSignBtn'),
            onClick: () => openConsentDialog(prompt),
          }),
        ),
      ),
    );
  }
}

async function decideApproval(id, approved, comment) {
  try {
    await apiRequest(`/api/approvals/${encodeURIComponent(id)}/decide`, {
      method: 'POST',
      body: { approved, comment: comment || null },
    });
    await loadApprovals();
    showToast(
      approved
        ? state.lang === 'zh'
          ? '审批已通过'
          : 'Approval stage approved.'
        : state.lang === 'zh'
          ? '审批已驳回'
          : 'Approval rejected.',
      approved ? 'ok' : 'warn',
    );
  } catch (err) {
    showToast(`Decision failed: ${err.message}`, 'danger');
  }
}

async function cancelApproval(id) {
  try {
    await apiRequest(`/api/approvals/${encodeURIComponent(id)}/cancel`, { method: 'POST' });
    await loadApprovals();
    showToast(state.lang === 'zh' ? '审批单已撤回' : 'Approval withdrawn.', 'info');
  } catch (err) {
    showToast(`Withdraw failed: ${err.message}`, 'danger');
  }
}

function initApprovalsHandlers() {
  byId('approvals-refresh-btn').addEventListener('click', () => {
    Promise.all([loadApprovals(), loadConsents()]);
  });

  for (const btn of document.querySelectorAll('[data-approval-tab]')) {
    btn.addEventListener('click', () => selectApprovalTab(btn.dataset.approvalTab));
  }

  byId('oa-template-select').addEventListener('change', renderOaTemplateFormFields);
  byId('oa-status-filter').addEventListener('change', (e) => {
    state.approvalStatusFilter = e.target.value;
    renderApprovalsView();
  });

  byId('oa-approval-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const tplId = byId('oa-template-select').value;
    const tpl = state.approvalTemplates.find((x) => x.id === tplId);
    if (!tpl) return;

    const title = byId('oa-title-input').value.trim();
    const fields = {};
    for (const input of document.querySelectorAll('[data-oa-field-key]')) {
      fields[input.dataset.oaFieldKey] = input.value.trim();
    }

    const stages = [];
    const s1 = byId('oa-stage1-approver').value;
    const s2 = byId('oa-stage2-approver').value;
    if (s1) stages.push({ label: state.lang === 'zh' ? '一级审核' : 'Stage 1 Review', approver_id: s1 });
    if (s2 && s2 !== s1) {
      stages.push({ label: state.lang === 'zh' ? '二级终审' : 'Stage 2 Final Approval', approver_id: s2 });
    }

    const statusEl = byId('oa-submit-status');
    statusEl.textContent = state.lang === 'zh' ? '提交中...' : 'Submitting...';
    try {
      await apiRequest('/api/approvals', {
        method: 'POST',
        body: {
          template_id: tpl.id,
          category: tpl.category,
          title,
          fields,
          stages,
        },
      });
      byId('oa-title-input').value = '';
      renderOaTemplateFormFields();
      statusEl.textContent = '';
      await Promise.all([loadApprovals(), loadMessages()]);
      showToast(state.lang === 'zh' ? 'OA 审批已提交' : 'OA approval submitted.', 'ok');
    } catch (err) {
      statusEl.textContent = '';
      showToast(`Submit approval failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 5: CALENDAR & BUILT-IN LIVE WEBRTC VIDEO MEETING ROOM
// ============================================================================

async function loadCalendarEvents() {
  try {
    const data = await apiRequest('/api/calendar/events');
    state.calendarEvents = extractList(data, ['events', 'items']);
    renderCalendarView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load calendar events: ${err.message}`, 'danger');
  }
}

function toDatetimeLocalValue(date) {
  const pad = (n) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function initDefaultMeetingTimes() {
  const startEl = byId('cal-start');
  const endEl = byId('cal-end');
  if (startEl && !startEl.value) {
    const start = new Date(Date.now() + 30 * 60 * 1000);
    start.setMinutes(Math.ceil(start.getMinutes() / 15) * 15, 0, 0);
    const end = new Date(start.getTime() + 45 * 60 * 1000);
    startEl.value = toDatetimeLocalValue(start);
    endEl.value = toDatetimeLocalValue(end);
  }
}

function renderCalendarView() {
  initDefaultMeetingTimes();

  // Room Panel Selector
  const roomSelect = byId('cal-room-panel');
  const prevRoom = roomSelect.value;
  roomSelect.replaceChildren(
    el('option', { value: '', text: t('calendar.noRoomPanel') }),
    ...state.panels.map((p) =>
      el('option', {
        value: p.panel_id,
        selected: p.panel_id === prevRoom,
        text: `${p.room_name || p.panel_id} (${p.panel_id})`,
      }),
    ),
  );

  // Attendee Picker
  const picker = byId('cal-attendees-picker');
  const checkedSet = new Set(
    [...picker.querySelectorAll('input[type="checkbox"]:checked')].map((elBox) => elBox.value),
  );
  picker.replaceChildren(
    ...state.members
      .filter((m) => m.active)
      .map((m) =>
        el(
          'label',
          { className: 'checkbox-pill' },
          el('input', {
            type: 'checkbox',
            value: m.id,
            checked: checkedSet.size > 0 ? checkedSet.has(m.id) : true,
          }),
          el('span', { text: m.display_name }),
        ),
      ),
  );

  // Events list
  byId('calendar-count-pill').textContent = String(state.calendarEvents.length);
  const listEl = byId('calendar-events-list');
  if (state.calendarEvents.length === 0) {
    listEl.replaceChildren(el('p', { className: 'muted-text', text: t('calendar.emptyAgenda') }));
    return;
  }

  const sorted = [...state.calendarEvents].sort(
    (a, b) => new Date(a.start_at).getTime() - new Date(b.start_at).getTime(),
  );
  const me = currentUser();

  listEl.replaceChildren(
    ...sorted.map((ev) => {
      const attendees = Array.isArray(ev.attendees) ? ev.attendees : [];
      const myRsvp = me
        ? attendees.find((a) => a.user_id === me.id || a.user_id === me.email)
        : null;
      const canReschedule = Boolean(
        me && (isAdminOrOwner() || ev.organizer_id === me.id || ev.organizer_id === me.email),
      );
      const isEditing = canReschedule && state.editingEventId === ev.id;

      let rescheduleForm = null;
      if (isEditing) {
        const titleInput = el('input', {
          type: 'text',
          id: `resched-title-${ev.id}`,
          value: ev.title || '',
          required: true,
          autocomplete: 'off',
        });
        const startInput = el('input', {
          type: 'datetime-local',
          id: `resched-start-${ev.id}`,
          value: toDatetimeLocalValue(new Date(ev.start_at)),
          required: true,
        });
        const endInput = el('input', {
          type: 'datetime-local',
          id: `resched-end-${ev.id}`,
          value: toDatetimeLocalValue(new Date(ev.end_at)),
          required: true,
        });
        const roomSel = el(
          'select',
          { id: `resched-room-${ev.id}` },
          el('option', { value: '', selected: !ev.room_panel_id, text: t('calendar.noRoomPanel') }),
          ...state.panels.map((p) =>
            el('option', {
              value: p.panel_id,
              selected: p.panel_id === ev.room_panel_id,
              text: `${p.room_name || p.panel_id} (${p.panel_id})`,
            }),
          ),
        );

        rescheduleForm = el(
          'form',
          {
            className: 'event-reschedule-form',
            onSubmit: async (e) => {
              e.preventDefault();
              await rescheduleCalendarEvent(ev.id, {
                title: titleInput.value.trim(),
                startVal: startInput.value,
                endVal: endInput.value,
                roomPanelId: roomSel.value || null,
              });
            },
          },
          el(
            'div',
            { className: 'field' },
            el('label', { for: titleInput.id, text: t('calendar.eventTitle') }),
            titleInput,
          ),
          el(
            'div',
            { className: 'form-row-2' },
            el(
              'div',
              { className: 'field' },
              el('label', { for: startInput.id, text: t('calendar.startTime') }),
              startInput,
            ),
            el(
              'div',
              { className: 'field' },
              el('label', { for: endInput.id, text: t('calendar.endTime') }),
              endInput,
            ),
          ),
          el(
            'div',
            { className: 'field' },
            el('label', { for: roomSel.id, text: t('calendar.roomPanel') }),
            roomSel,
          ),
          el(
            'div',
            { className: 'btn-group' },
            el('button', { type: 'submit', className: 'btn btn-primary btn-xs', text: t('calendar.saveReschedule') }),
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              text: t('common.cancel'),
              onClick: () => {
                state.editingEventId = null;
                renderCalendarView();
              },
            }),
          ),
        );
      }

      return el(
        'article',
        { className: 'event-card' },
        el(
          'div',
          { className: 'event-card-top' },
          el(
            'div',
            null,
            el('strong', { text: ev.title }),
            el('div', {
              className: 'muted-text tabular',
              text: `${formatTimestamp(ev.start_at)} → ${formatTimestamp(ev.end_at)}`,
            }),
          ),
          el(
            'div',
            { className: 'btn-group' },
            el('span', { className: 'badge-neutral mono', text: ev.meeting_room_code }),
            ev.room_panel_id
              ? el('span', { className: 'status-pill status-info mono', text: `📺 ${ev.room_panel_id}` })
              : null,
          ),
        ),
        ev.description ? el('p', { className: 'muted-text', text: ev.description }) : null,
        el(
          'div',
          { className: 'btn-group' },
          ...attendees.map((att) => {
            const cls =
              att.status === 'accepted'
                ? 'status-ok'
                : att.status === 'declined'
                  ? 'status-danger'
                  : att.status === 'tentative'
                    ? 'status-warn'
                    : 'status-neutral';
            return el('span', {
              className: `status-pill ${cls}`,
              text: `${resolveUserName(att.user_id)} · ${att.status}`,
            });
          }),
        ),
        rescheduleForm,
        el(
          'div',
          { className: 'event-rsvp-row' },
          el(
            'div',
            { className: 'btn-group' },
            el('button', {
              type: 'button',
              className: `btn btn-xs ${myRsvp && myRsvp.status === 'accepted' ? 'btn-emerald' : 'btn-secondary'}`,
              text: t('calendar.rsvpAccepted'),
              onClick: () => rsvpCalendarEvent(ev.id, 'accepted'),
            }),
            el('button', {
              type: 'button',
              className: `btn btn-xs ${myRsvp && myRsvp.status === 'tentative' ? 'btn-amber' : 'btn-secondary'}`,
              text: t('calendar.rsvpTentative'),
              onClick: () => rsvpCalendarEvent(ev.id, 'tentative'),
            }),
            el('button', {
              type: 'button',
              className: `btn btn-xs ${myRsvp && myRsvp.status === 'declined' ? 'btn-danger-outline' : 'btn-secondary'}`,
              text: t('calendar.rsvpDeclined'),
              onClick: () => rsvpCalendarEvent(ev.id, 'declined'),
            }),
          ),
          el(
            'div',
            { className: 'btn-group' },
            el('button', {
              type: 'button',
              className: 'btn btn-omlx btn-xs',
              title: state.lang === 'zh' ? '交给助理准备会议纪要与议程' : 'Ask Agent to prep for this event',
              text: state.lang === 'zh' ? '✨ 交给助理' : '✨ Ask Agent',
              onClick: () => {
                const whenText = `${formatTimestamp(ev.start_at)} → ${formatTimestamp(ev.end_at)}`;
                const suggestedInstruction =
                  state.lang === 'zh'
                    ? `请为即将开始的日程「${ev.title}」（时间：${whenText}${ev.meeting_room_code ? `，会议室 ${ev.meeting_room_code}` : ''}）调用只读工具检索相关邮件、文档与待办，整理一份简洁的会前简报和行动清单。`
                    : `Prepare a concise meeting brief and action checklist for "${ev.title}" (${whenText}${ev.meeting_room_code ? `, room ${ev.meeting_room_code}` : ''}). Use L0 read tools to check related mail, docs, and open tasks.`;
                switchView('today');
                personalDesk?.prefillContext?.({
                  eventId: ev.id,
                  label: ev.title,
                  suggestedKind: 'daily_briefing',
                  suggestedInstruction,
                });
                showToast(
                  state.lang === 'zh'
                    ? `✨ 已将日程「${ev.title}」填入助理对话`
                    : `✨ Loaded event "${ev.title}" into Agent Thread.`,
                  'info',
                );
              },
            }),
            el('button', {
              type: 'button',
              className: 'btn btn-primary btn-xs',
              text: `🎥 ${t('calendar.joinVideo')}`,
              onClick: () => joinWebRtcMeeting(ev.meeting_room_code, ev.title, ev.room_panel_id),
            }),
            el('button', {
              type: 'button',
              className: 'btn btn-emerald btn-xs',
              text: `📺 ${t('calendar.castToPanel')}`,
              onClick: () => castMeetingToPanel(ev.room_panel_id),
            }),
            el('a', {
              className: 'btn btn-secondary btn-xs',
              href: `/api/calendar/events/${encodeURIComponent(ev.id)}/ics`,
              download: `${ev.id}.ics`,
              text: `📅 ${t('calendar.downloadIcs')}`,
            }),
            canReschedule
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-secondary btn-xs',
                  text: `🗓 ${t('calendar.rescheduleBtn')}`,
                  onClick: () => {
                    state.editingEventId = isEditing ? null : ev.id;
                    setBanner('calendar-conflict-banner', '');
                    renderCalendarView();
                  },
                })
              : null,
            el('button', {
              type: 'button',
              className: 'btn btn-danger-outline btn-xs',
              text: t('common.delete'),
              onClick: () => deleteCalendarEvent(ev.id),
            }),
          ),
        ),
      );
    }),
  );
}

async function rescheduleCalendarEvent(id, { title, startVal, endVal, roomPanelId }) {
  setBanner('calendar-conflict-banner', '');
  if (!title || !startVal || !endVal) return;

  const startDate = new Date(startVal);
  const endDate = new Date(endVal);
  if (Number.isNaN(startDate.getTime()) || Number.isNaN(endDate.getTime()) || endDate <= startDate) {
    setBanner('calendar-conflict-banner', `✕ ${t('calendar.invalidRange')}`, 'danger');
    showToast(t('calendar.invalidRange'), 'danger');
    return;
  }

  try {
    await apiRequest(`/api/calendar/events/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: {
        title,
        start_at: startDate.toISOString(),
        end_at: endDate.toISOString(),
        room_panel_id: roomPanelId,
      },
    });
    state.editingEventId = null;
    await loadCalendarEvents();
    showToast(t('calendar.rescheduled'), 'ok');
  } catch (err) {
    if (err.status === 409) {
      setBanner(
        'calendar-conflict-banner',
        state.lang === 'zh'
          ? `✕ 会议室时段冲突 (409 Conflict): ${err.message}`
          : `✕ Room Booking Conflict (409 Conflict): ${err.message}`,
        'danger',
      );
      const banner = byId('calendar-conflict-banner');
      if (banner) banner.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    } else {
      setBanner('calendar-conflict-banner', `✕ ${err.message}`, 'danger');
    }
    showToast(err.message, 'danger');
  }
}

async function rsvpCalendarEvent(id, status) {
  try {
    await apiRequest(`/api/calendar/events/${encodeURIComponent(id)}/rsvp`, {
      method: 'POST',
      body: { status },
    });
    await loadCalendarEvents();
    showToast(`RSVP updated to ${status}.`, 'ok');
  } catch (err) {
    showToast(`RSVP failed: ${err.message}`, 'danger');
  }
}

async function deleteCalendarEvent(id) {
  try {
    await apiRequest(`/api/calendar/events/${encodeURIComponent(id)}`, { method: 'DELETE' });
    await loadCalendarEvents();
    showToast(state.lang === 'zh' ? '会议已取消' : 'Meeting cancelled.', 'info');
  } catch (err) {
    showToast(`Delete meeting failed: ${err.message}`, 'danger');
  }
}

function castMeetingToPanel(panelId) {
  const target = panelId || state.selectedPanelId || (state.panels[0] && state.panels[0].panel_id);
  if (target) {
    selectPanel(target);
  }
  switchView('panels');
  showToast(
    state.lang === 'zh'
      ? `已切换至会议大屏 ${target || ''}，点击“投送本机屏幕”或“投送演示幻灯片”即可开始投屏`
      : `Switched to panel ${target || ''}. Click "Cast Screen" or "Cast Demo Slide" to present.`,
    'info',
  );
}

// ============================================================================
// Built-in Multi-Party WebRTC Video / Audio / Screen-Share Room (/ws/meeting/{id})
// ============================================================================

function sendMeetingSignal(payload) {
  const m = state.meeting;
  if (m.ws && m.ws.readyState === WebSocket.OPEN) {
    m.ws.send(JSON.stringify(payload));
  }
}

function updateMeetingControlButtons() {
  const m = state.meeting;
  const micBtn = byId('meeting-toggle-mic-btn');
  const camBtn = byId('meeting-toggle-cam-btn');
  const scrBtn = byId('meeting-toggle-screen-btn');
  const handBtn = byId('meeting-toggle-hand-btn');

  micBtn.setAttribute('aria-pressed', m.audioEnabled ? 'true' : 'false');
  micBtn.textContent = m.audioEnabled ? `🎙 ${t('meeting.micOn')}` : `🔇 ${t('meeting.micMuted')}`;
  camBtn.setAttribute('aria-pressed', m.videoEnabled ? 'true' : 'false');
  camBtn.textContent = m.videoEnabled ? `📹 ${t('meeting.camOn')}` : `🚫 ${t('meeting.camOff')}`;
  scrBtn.setAttribute('aria-pressed', m.screenSharing ? 'true' : 'false');
  scrBtn.textContent = m.screenSharing ? `⏹ ${t('meeting.stopShare')}` : `🖥 ${t('meeting.shareScreen')}`;
  handBtn.setAttribute('aria-pressed', m.handRaised ? 'true' : 'false');
  handBtn.textContent = m.handRaised ? `✋ ${t('meeting.lowerHand')}` : `✋ ${t('meeting.raiseHand')}`;
}

function renderMeetingVideoGrid() {
  const m = state.meeting;
  const grid = byId('meeting-video-grid');
  if (!m.active) {
    grid.replaceChildren();
    return;
  }

  const tiles = [];
  for (const [peerId, participant] of m.participants.entries()) {
    const isMe = peerId === m.myPeerId;
    const stream = isMe
      ? m.screenSharing && m.screenStream
        ? m.screenStream
        : m.localStream
      : (m.peers.get(peerId) && m.peers.get(peerId).stream) || null;
    const hasLiveVideo = Boolean(
      stream && stream.getVideoTracks().some((tr) => tr.readyState === 'live' && tr.enabled),
    );

    const tile = el('div', { className: 'video-tile' });
    if (hasLiveVideo) {
      const video = el('video', { autoplay: true, playsinline: true, muted: isMe });
      video.srcObject = stream;
      tile.appendChild(video);
    } else {
      tile.appendChild(
        el(
          'div',
          { className: 'video-tile-placeholder' },
          el('span', { className: 'video-tile-avatar', text: userInitials(participant.display_name) }),
          el('span', { text: participant.display_name }),
        ),
      );
    }

    const badges = [
      participant.audio_enabled ? '🎙' : '🔇',
      participant.video_enabled ? '📹' : '📷✕',
      participant.screen_sharing ? '🖥' : '',
      participant.hand_raised ? '✋' : '',
    ]
      .filter(Boolean)
      .join(' ');

    tile.appendChild(
      el(
        'div',
        { className: 'video-tile-overlay' },
        el('span', { text: `${participant.display_name}${isMe ? ' (You)' : ''}` }),
        el('span', { text: badges }),
      ),
    );
    tiles.push(tile);
  }

  grid.replaceChildren(...tiles);
}

function renderMeetingChat() {
  const log = byId('meeting-chat-log');
  log.replaceChildren(
    ...state.meeting.chat.map((item) =>
      el(
        'div',
        { className: 'meeting-chat-msg' },
        el('strong', { text: `${item.display_name}: ` }),
        el('span', { text: item.body }),
      ),
    ),
  );
  log.scrollTop = log.scrollHeight;
}

function getOrCreatePeerConnection(remotePeerId) {
  const m = state.meeting;
  const existing = m.peers.get(remotePeerId);
  if (existing && existing.pc) return existing.pc;

  if (typeof RTCPeerConnection !== 'function') return null;

  const pc = new RTCPeerConnection({
    iceServers: [{ urls: 'stun:stun.l.google.com:19302' }],
  });
  const entry = { pc, stream: new MediaStream() };
  m.peers.set(remotePeerId, entry);

  const outboundStream = m.screenSharing && m.screenStream ? m.screenStream : m.localStream;
  if (outboundStream) {
    for (const track of outboundStream.getTracks()) {
      pc.addTrack(track, outboundStream);
    }
  }

  pc.addEventListener('icecandidate', (event) => {
    if (event.candidate) {
      sendMeetingSignal({
        type: 'ice_candidate',
        target_peer_id: remotePeerId,
        candidate: event.candidate.candidate,
        sdp_mid: event.candidate.sdpMid,
        sdp_mline_index: event.candidate.sdpMLineIndex,
      });
    }
  });

  pc.addEventListener('track', (event) => {
    const stream = event.streams && event.streams[0];
    if (stream) {
      entry.stream = stream;
    } else if (event.track) {
      entry.stream.addTrack(event.track);
    }
    renderMeetingVideoGrid();
  });

  return pc;
}

async function joinWebRtcMeeting(meetingId, title = 'Video Meeting', roomPanelId = null) {
  leaveWebRtcMeeting(false);

  const m = state.meeting;
  m.active = true;
  m.meetingId = meetingId;
  m.title = title;
  m.roomPanelId = roomPanelId;
  m.participants.clear();
  m.peers.clear();
  m.chat = [];
  m.handRaised = false;
  m.screenSharing = false;

  byId('meeting-room-panel').hidden = false;
  byId('meeting-room-title').textContent = title;
  byId('meeting-room-code-pill').textContent = meetingId;
  byId('meeting-room-sub').textContent = roomPanelId
    ? `Linked conference panel: ${roomPanelId}`
    : state.lang === 'zh'
      ? 'P2P Mesh WebRTC 实时音视频会议室'
      : 'Peer-to-peer WebRTC video & screen-share room';
  setBanner('meeting-notice-banner', '');

  // Graceful media capture with audio-only and chat-only fallback
  const mediaPill = byId('meeting-media-pill');
  if (navigator.mediaDevices && typeof navigator.mediaDevices.getUserMedia === 'function') {
    try {
      m.localStream = await navigator.mediaDevices.getUserMedia({ video: true, audio: true });
      m.audioEnabled = true;
      m.videoEnabled = true;
      mediaPill.className = 'status-pill status-ok';
      mediaPill.textContent = state.lang === 'zh' ? '音视频已就绪' : 'Audio + Video';
    } catch {
      try {
        m.localStream = await navigator.mediaDevices.getUserMedia({ video: false, audio: true });
        m.audioEnabled = true;
        m.videoEnabled = false;
        mediaPill.className = 'status-pill status-info';
        mediaPill.textContent = state.lang === 'zh' ? '仅音频模式' : 'Audio Only';
      } catch {
        m.localStream = null;
        m.audioEnabled = false;
        m.videoEnabled = false;
        mediaPill.className = 'status-pill status-warn';
        mediaPill.textContent = state.lang === 'zh' ? '聊天 / 屏幕共享模式' : 'Chat / Screen-Share Mode';
        setBanner(
          'meeting-notice-banner',
          state.lang === 'zh'
            ? '未获取到摄像头或麦克风权限，已自动降级为会中聊天与屏幕共享模式。'
            : 'Camera/microphone permission unavailable — joined in chat & screen-share fallback mode.',
          'info',
        );
      }
    }
  } else {
    m.localStream = null;
    m.audioEnabled = false;
    m.videoEnabled = false;
    mediaPill.className = 'status-pill status-warn';
    mediaPill.textContent = 'Chat Mode';
  }
  updateMeetingControlButtons();

  // Connect signaling WebSocket (/ws/meeting/{meeting_id})
  const wsPill = byId('meeting-ws-pill');
  wsPill.className = 'status-pill status-warn';
  wsPill.textContent = 'Connecting...';

  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = new WebSocket(`${proto}//${window.location.host}/ws/meeting/${encodeURIComponent(meetingId)}`);
  m.ws = ws;

  ws.addEventListener('open', () => {
    if (m.ws !== ws) return;
    wsPill.className = 'status-pill status-ok';
    wsPill.textContent = state.lang === 'zh' ? '信令已连接' : 'Signaling Live';
    const me = currentUser();
    sendMeetingSignal({
      type: 'join',
      display_name: (me && me.display_name) || 'Guest',
      audio_enabled: m.audioEnabled,
      video_enabled: m.videoEnabled,
    });
  });

  ws.addEventListener('message', async (event) => {
    if (m.ws !== ws || typeof event.data !== 'string') return;
    let msg;
    try {
      msg = JSON.parse(event.data);
    } catch {
      return;
    }

    switch (msg.type) {
      case 'room_joined': {
        m.myPeerId = msg.peer_id;
        m.participants.clear();
        for (const p of msg.participants || []) {
          m.participants.set(p.peer_id, p);
        }
        renderMeetingVideoGrid();
        // Newcomer initiates WebRTC offers to all existing peers
        for (const [peerId] of m.participants.entries()) {
          if (peerId === m.myPeerId) continue;
          const pc = getOrCreatePeerConnection(peerId);
          if (pc) {
            try {
              const offer = await pc.createOffer();
              await pc.setLocalDescription(offer);
              sendMeetingSignal({ type: 'offer', target_peer_id: peerId, sdp: offer.sdp });
            } catch {
              // Graceful degradation if SDP creation fails
            }
          }
        }
        break;
      }
      case 'peer_joined': {
        if (msg.participant && msg.participant.peer_id) {
          m.participants.set(msg.participant.peer_id, msg.participant);
          renderMeetingVideoGrid();
        }
        break;
      }
      case 'peer_left': {
        const peer = m.peers.get(msg.peer_id);
        if (peer && peer.pc) peer.pc.close();
        m.peers.delete(msg.peer_id);
        m.participants.delete(msg.peer_id);
        renderMeetingVideoGrid();
        break;
      }
      case 'offer': {
        const pc = getOrCreatePeerConnection(msg.from_peer_id);
        if (pc) {
          try {
            await pc.setRemoteDescription({ type: 'offer', sdp: msg.sdp });
            const answer = await pc.createAnswer();
            await pc.setLocalDescription(answer);
            sendMeetingSignal({ type: 'answer', target_peer_id: msg.from_peer_id, sdp: answer.sdp });
          } catch {
            // Ignore negotiation errors
          }
        }
        break;
      }
      case 'answer': {
        const peer = m.peers.get(msg.from_peer_id);
        if (peer && peer.pc) {
          try {
            await peer.pc.setRemoteDescription({ type: 'answer', sdp: msg.sdp });
          } catch {
            // Ignore remote answer errors
          }
        }
        break;
      }
      case 'ice_candidate': {
        const peer = m.peers.get(msg.from_peer_id);
        if (peer && peer.pc && msg.candidate) {
          try {
            await peer.pc.addIceCandidate({
              candidate: msg.candidate,
              sdpMid: msg.sdp_mid,
              sdpMLineIndex: msg.sdp_mline_index,
            });
          } catch {
            // Ignore late ICE candidates
          }
        }
        break;
      }
      case 'media_state': {
        const p = m.participants.get(msg.peer_id);
        if (p) {
          p.audio_enabled = Boolean(msg.audio_enabled);
          p.video_enabled = Boolean(msg.video_enabled);
          p.screen_sharing = Boolean(msg.screen_sharing);
          renderMeetingVideoGrid();
        }
        break;
      }
      case 'raise_hand': {
        const p = m.participants.get(msg.peer_id);
        if (p) {
          p.hand_raised = Boolean(msg.raised);
          renderMeetingVideoGrid();
        }
        break;
      }
      case 'meeting_chat': {
        m.chat.push({
          peer_id: msg.peer_id,
          display_name: msg.display_name || 'Participant',
          body: msg.body || '',
          timestamp: msg.timestamp,
        });
        renderMeetingChat();
        break;
      }
      case 'error': {
        setBanner('meeting-notice-banner', msg.message || 'Meeting signaling error', 'danger');
        break;
      }
      default:
        break;
    }
  });

  ws.addEventListener('close', () => {
    if (m.ws !== ws) return;
    wsPill.className = 'status-pill status-neutral';
    wsPill.textContent = 'Disconnected';
  });
}

function leaveWebRtcMeeting(notify = true) {
  const m = state.meeting;
  if (notify && m.active) {
    sendMeetingSignal({ type: 'leave' });
  }
  if (m.ws) {
    try {
      m.ws.onclose = null;
      m.ws.close();
    } catch {
      // Ignore
    }
    m.ws = null;
  }
  for (const [, peer] of m.peers.entries()) {
    if (peer.pc) peer.pc.close();
  }
  m.peers.clear();
  m.participants.clear();

  if (m.localStream) {
    for (const tr of m.localStream.getTracks()) tr.stop();
    m.localStream = null;
  }
  if (m.screenStream) {
    for (const tr of m.screenStream.getTracks()) tr.stop();
    m.screenStream = null;
  }
  m.active = false;
  m.meetingId = null;
  m.myPeerId = null;
  m.screenSharing = false;
  m.handRaised = false;
  byId('meeting-room-panel').hidden = true;
}

async function toggleMeetingScreenShare() {
  const m = state.meeting;
  if (!m.active) return;

  if (m.screenSharing) {
    if (m.screenStream) {
      for (const tr of m.screenStream.getTracks()) tr.stop();
      m.screenStream = null;
    }
    m.screenSharing = false;
    const camTrack = m.localStream && m.localStream.getVideoTracks()[0];
    for (const [, peer] of m.peers.entries()) {
      const sender = peer.pc.getSenders().find((s) => s.track && s.track.kind === 'video');
      if (sender && camTrack) await sender.replaceTrack(camTrack);
    }
  } else {
    if (!navigator.mediaDevices || typeof navigator.mediaDevices.getDisplayMedia !== 'function') {
      showToast('Screen sharing is unavailable in this browser.', 'warn');
      return;
    }
    try {
      const stream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
      m.screenStream = stream;
      m.screenSharing = true;
      const [screenTrack] = stream.getVideoTracks();
      if (screenTrack) {
        screenTrack.addEventListener('ended', () => {
          if (state.meeting.screenSharing) toggleMeetingScreenShare();
        });
        for (const [, peer] of m.peers.entries()) {
          const sender = peer.pc.getSenders().find((s) => s.track && s.track.kind === 'video');
          if (sender) {
            await sender.replaceTrack(screenTrack);
          } else {
            peer.pc.addTrack(screenTrack, stream);
          }
        }
      }
    } catch (err) {
      showToast(`Screen share cancelled: ${err.message}`, 'warn');
      return;
    }
  }

  sendMeetingSignal({
    type: 'media_state',
    audio_enabled: m.audioEnabled,
    video_enabled: m.videoEnabled || m.screenSharing,
    screen_sharing: m.screenSharing,
  });
  updateMeetingControlButtons();
  renderMeetingVideoGrid();
}

function initCalendarAndMeetingHandlers() {
  byId('calendar-refresh-btn').addEventListener('click', loadCalendarEvents);

  byId('instant-meeting-btn').addEventListener('click', () => {
    const code = `MTG-${Math.floor(100 + Math.random() * 900)}-${Math.floor(100 + Math.random() * 900)}`;
    joinWebRtcMeeting(
      code,
      state.lang === 'zh' ? '即时视频会议' : 'Instant Video Meeting',
      state.selectedPanelId,
    );
  });

  byId('schedule-meeting-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('calendar-conflict-banner', '');
    const title = byId('cal-title').value.trim();
    const description = byId('cal-desc').value.trim();
    const startVal = byId('cal-start').value;
    const endVal = byId('cal-end').value;
    const roomPanelId = byId('cal-room-panel').value || null;
    const sendInvites = Boolean(byId('cal-send-invites') && byId('cal-send-invites').checked);
    const attendeeIds = [...document.querySelectorAll('#cal-attendees-picker input:checked')].map(
      (c) => c.value,
    );

    if (!title || !startVal || !endVal) return;

    const startIso = new Date(startVal).toISOString();
    const endIso = new Date(endVal).toISOString();

    try {
      await apiRequest('/api/calendar/events', {
        method: 'POST',
        body: {
          title,
          description,
          attendee_ids: attendeeIds,
          start_at: startIso,
          end_at: endIso,
          room_panel_id: roomPanelId,
          send_invites: sendInvites,
        },
      });
      byId('cal-title').value = '';
      byId('cal-desc').value = '';
      await Promise.all([loadCalendarEvents(), sendInvites ? loadMail() : Promise.resolve()]);
      showToast(state.lang === 'zh' ? `已预约会议「${title}」` : `Scheduled meeting '${title}'.`, 'ok');
    } catch (err) {
      if (err.status === 409) {
        setBanner(
          'calendar-conflict-banner',
          state.lang === 'zh'
            ? `✕ 会议室时段冲突 (409 Conflict): ${err.message}`
            : `✕ Room Booking Conflict (409 Conflict): ${err.message}`,
          'danger',
        );
      } else {
        setBanner('calendar-conflict-banner', `✕ ${err.message}`, 'danger');
      }
      showToast(err.message, 'danger');
    }
  });

  byId('meeting-leave-btn').addEventListener('click', () => leaveWebRtcMeeting(true));
  byId('meeting-copy-code-btn').addEventListener('click', () => {
    if (state.meeting.meetingId) copyText(state.meeting.meetingId, state.meeting.meetingId);
  });
  byId('meeting-cast-panel-btn').addEventListener('click', () => {
    castMeetingToPanel(state.meeting.roomPanelId);
  });

  byId('meeting-toggle-mic-btn').addEventListener('click', () => {
    const m = state.meeting;
    m.audioEnabled = !m.audioEnabled;
    if (m.localStream) {
      for (const tr of m.localStream.getAudioTracks()) tr.enabled = m.audioEnabled;
    }
    sendMeetingSignal({
      type: 'media_state',
      audio_enabled: m.audioEnabled,
      video_enabled: m.videoEnabled,
      screen_sharing: m.screenSharing,
    });
    updateMeetingControlButtons();
    renderMeetingVideoGrid();
  });

  byId('meeting-toggle-cam-btn').addEventListener('click', () => {
    const m = state.meeting;
    m.videoEnabled = !m.videoEnabled;
    if (m.localStream) {
      for (const tr of m.localStream.getVideoTracks()) tr.enabled = m.videoEnabled;
    }
    sendMeetingSignal({
      type: 'media_state',
      audio_enabled: m.audioEnabled,
      video_enabled: m.videoEnabled,
      screen_sharing: m.screenSharing,
    });
    updateMeetingControlButtons();
    renderMeetingVideoGrid();
  });

  byId('meeting-toggle-screen-btn').addEventListener('click', toggleMeetingScreenShare);

  byId('meeting-toggle-hand-btn').addEventListener('click', () => {
    const m = state.meeting;
    m.handRaised = !m.handRaised;
    sendMeetingSignal({ type: 'raise_hand', raised: m.handRaised });
    updateMeetingControlButtons();
    renderMeetingVideoGrid();
  });

  byId('meeting-chat-form').addEventListener('submit', (e) => {
    e.preventDefault();
    const input = byId('meeting-chat-input');
    const body = input.value.trim();
    if (!body) return;
    sendMeetingSignal({ type: 'meeting_chat', body });
    input.value = '';
  });
}

// ============================================================================
// VIEW 6: CONFERENCE PANELS & WIRELESS CASTING (FLAGSHIP PRESERVED)
// ============================================================================

async function loadPanels() {
  try {
    const data = await apiRequest('/api/panels');
    state.panels = extractList(data, ['panels', 'items']);
    if (!state.selectedPanelId && state.panels.length > 0) {
      state.selectedPanelId = state.panels[0].panel_id;
    } else if (
      state.selectedPanelId &&
      !state.panels.some((p) => p.panel_id === state.selectedPanelId)
    ) {
      state.selectedPanelId = state.panels.length > 0 ? state.panels[0].panel_id : null;
    }
    renderPanelsView();
    renderSopPanelSelector();
    renderCalendarView();
    renderHeaderAndRail();
    if (state.selectedPanelId && state.wsPanelId !== state.selectedPanelId) {
      connectPanelWebSocket(state.selectedPanelId);
    }
  } catch (err) {
    showToast(`Failed to load panels: ${err.message}`, 'danger');
  }
}

async function loadActions() {
  try {
    const data = await apiRequest('/api/actions');
    state.actions = extractList(data, ['actions', 'items']);
    renderCordonActions();
  } catch (err) {
    showToast(`Failed to load Cordon actions: ${err.message}`, 'danger');
  }
}

function getSelectedPanel() {
  return state.panels.find((p) => p.panel_id === state.selectedPanelId) || null;
}

function selectPanel(panelId) {
  if (!panelId) return;
  if (state.selectedPanelId !== panelId) {
    stopWirelessCast(false);
    state.selectedPanelId = panelId;
    clearLastFrame();
    renderPanelsView();
    connectPanelWebSocket(panelId);
  }
}

function renderPanelsView() {
  byId('fleet-count-pill').textContent = String(state.panels.length);

  const fleetList = byId('fleet-list');
  if (state.panels.length === 0) {
    fleetList.replaceChildren(
      el('p', {
        className: 'muted-text',
        text:
          state.lang === 'zh'
            ? '暂无已注册的会议室大屏。使用 --demo 启动服务端或接入安卓代理客户端。'
            : 'No conference panels registered. Start workdeck-server with --demo or connect an Android agent.',
      }),
    );
  } else {
    fleetList.replaceChildren(
      ...state.panels.map((panel) => {
        const active = panel.panel_id === state.selectedPanelId;
        const caps = panel.capabilities || {};
        const tel = panel.telemetry || {};
        const badges = [];
        if (caps.device_owner) badges.push(el('span', { className: 'cap-badge cap-on', text: 'Device Owner' }));
        if (caps.accessibility) badges.push(el('span', { className: 'cap-badge cap-on', text: 'Accessibility' }));
        if (caps.media_projection) badges.push(el('span', { className: 'cap-badge cap-on', text: 'MediaProjection' }));
        if (caps.cast_receiver) badges.push(el('span', { className: 'cap-badge cap-on', text: 'Cast Receiver' }));
        if (panel.simulated) badges.push(el('span', { className: 'badge-neutral', text: 'Demo Sim' }));

        const telemetryParts = [];
        if (typeof tel.battery_pct === 'number' && tel.battery_pct >= 0) {
          telemetryParts.push(`${tel.battery_pct}%${tel.is_charging ? ' ⚡' : ''}`);
        }
        if (typeof tel.temperature_c === 'number') {
          telemetryParts.push(`${tel.temperature_c.toFixed(1)}°C`);
        }
        if (tel.in_meeting) telemetryParts.push('In Meeting');

        return el(
          'button',
          {
            type: 'button',
            className: 'fleet-card',
            'aria-current': active ? 'true' : 'false',
            onClick: () => selectPanel(panel.panel_id),
          },
          el(
            'div',
            { className: 'fleet-card-top' },
            el('span', { className: 'fleet-room', text: panel.room_name || panel.panel_id }),
            el(
              'span',
              { className: `status-pill ${panel.online ? 'status-ok' : 'status-neutral'}` },
              el('span', { className: 'status-dot', 'aria-hidden': 'true' }),
              panel.online ? (state.lang === 'zh' ? '在线' : 'Online') : state.lang === 'zh' ? '离线' : 'Offline',
            ),
          ),
          el('div', {
            className: 'fleet-meta mono',
            text: `${panel.model || 'Android Panel'} · API ${panel.android_api_level ?? '?'} · v${panel.app_version || '?'}`,
          }),
          telemetryParts.length > 0
            ? el('div', { className: 'fleet-meta tabular', text: telemetryParts.join(' · ') })
            : null,
          el('div', { className: 'fleet-badges' }, badges),
        );
      }),
    );
  }

  renderActivePanelHeader();
  renderCordonActions();
  redrawPanelCanvas();
}

function renderActivePanelHeader() {
  const panel = getSelectedPanel();
  if (!panel) {
    byId('active-panel-title').textContent = t('panels.noPanelSelected');
    byId('active-panel-meta').textContent = '';
    byId('active-panel-online-pill').className = 'status-pill status-neutral';
    byId('active-panel-online-pill').textContent = 'Offline';
    byId('active-panel-consent-pill').className = 'status-pill status-warn';
    byId('active-panel-consent-pill').textContent = 'Consent Required';
    byId('active-cast-code').textContent = '------';
    byId('active-cast-mode').textContent = 'idle';
    byId('active-panel-capabilities').replaceChildren();
    return;
  }

  byId('active-panel-title').textContent = panel.room_name || panel.panel_id;
  const tel = panel.telemetry || {};
  const metaParts = [
    panel.panel_id,
    panel.model || 'Conference Panel',
    `Android API ${panel.android_api_level ?? '?'}`,
    `v${panel.app_version || '?'} (${panel.version_code ?? '?'})`,
  ];
  if (typeof tel.battery_pct === 'number' && tel.battery_pct >= 0) {
    metaParts.push(`${tel.battery_pct}%${tel.is_charging ? ' ⚡' : ''}`);
  }
  if (typeof tel.temperature_c === 'number') {
    metaParts.push(`${tel.temperature_c.toFixed(1)}°C`);
  }
  byId('active-panel-meta').textContent = metaParts.join(' · ');

  const onlinePill = byId('active-panel-online-pill');
  onlinePill.className = `status-pill ${panel.online ? 'status-ok' : 'status-neutral'}`;
  onlinePill.textContent = panel.online
    ? panel.simulated
      ? '● Online (Sim)'
      : '● Online'
    : '○ Offline';

  const consentPill = byId('active-panel-consent-pill');
  consentPill.className = `status-pill ${panel.consent_active ? 'status-ok' : 'status-warn'}`;
  consentPill.textContent = panel.consent_active
    ? state.lang === 'zh'
      ? '✓ 远控已授权'
      : '✓ Consent Active'
    : state.lang === 'zh'
      ? '🔒 需先授权'
      : '🔒 Consent Required';

  const castCode = panel.cast_code || (tel && tel.active_cast_code) || '------';
  byId('active-cast-code').textContent = castCode;
  byId('active-cast-mode').textContent = panel.cast_mode || (state.castMode ? 'casting' : 'idle');

  const caps = panel.capabilities || {};
  const capDefs = [
    ['Device Owner (MDM)', caps.device_owner],
    ['Accessibility Input', caps.accessibility],
    ['MediaProjection Capture', caps.media_projection],
    ['Wireless Cast Receiver', caps.cast_receiver],
    ['Native Rust Core', caps.native_rust_core],
  ];
  byId('active-panel-capabilities').replaceChildren(
    ...capDefs.map(([label, enabled]) =>
      el('span', {
        className: `cap-badge ${enabled ? 'cap-on' : 'cap-off'}`,
        text: `${enabled ? '✓' : '○'} ${label}`,
      }),
    ),
  );

  if (panel.app_version && !state.otaDemoLoaded) {
    byId('ota-current-version').value = panel.app_version;
  }
  if (panel.version_code && !state.otaDemoLoaded) {
    byId('ota-current-code').value = String(panel.version_code);
  }
  if (panel.android_api_level && !state.otaDemoLoaded) {
    byId('ota-device-sdk').value = String(panel.android_api_level);
  }
}

function buildDefaultParamsForAction(actionName, panel) {
  const params = {};
  if (panel) params.panel_id = panel.panel_id;
  const lower = actionName.toLowerCase();
  if (lower.includes('volume')) {
    params.level = 55;
  } else if (lower.includes('input') || lower.includes('source')) {
    params.source = 'HDMI-1';
  } else if (lower.includes('notice') || lower.includes('banner') || lower.includes('message')) {
    params.message = 'Meeting starting in 5 minutes — Workdeck Ops';
  } else if (lower.includes('reboot') || lower.includes('restart')) {
    params.reason = 'Scheduled conference panel maintenance';
  } else if (lower.includes('kiosk') || lower.includes('lock')) {
    params.enabled = true;
  } else if (lower.includes('ota') || lower.includes('install')) {
    params.channel = 'stable';
  }
  return params;
}

function renderCordonActions() {
  const container = byId('cordon-action-groups');
  const panel = getSelectedPanel();
  const tiers = ['l0_read_only', 'l1_reversible_draft', 'l2_human_consent', 'l3_forbidden'];

  const grouped = new Map(tiers.map((tier) => [tier, []]));
  for (const act of state.actions) {
    // Keep the panel actions console focused on panel.* actions
    if (act.name && !act.name.startsWith('panel.')) continue;
    const tier = normalizeRiskTier(act.risk_tier) || 'l0_read_only';
    grouped.get(tier).push(act);
  }

  if (grouped.get('l3_forbidden').length === 0) {
    grouped.get('l3_forbidden').push({
      name: 'panel.factory.reset',
      description: 'Factory wipe panel storage (hard-denied by Cordon L3 policy)',
      risk_tier: 'l3_forbidden',
    });
  }

  const tierNodes = [];
  for (const tier of tiers) {
    const list = grouped.get(tier);
    if (!list || list.length === 0) continue;
    const meta = RISK_META[tier];

    tierNodes.push(
      el(
        'div',
        { className: 'tier-group' },
        el(
          'div',
          { className: 'tier-group-header' },
          el('span', {
            className: `risk-pill ${meta.pillClass}`,
            text: state.lang === 'zh' ? meta.labelZh : meta.labelEn,
          }),
        ),
        el(
          'div',
          { className: 'tier-action-grid' },
          ...list.map((act) =>
            el(
              'button',
              {
                type: 'button',
                className: `action-invoke-btn ${meta.btnClass}`,
                disabled: !panel,
                onClick: () => invokePanelAction(act),
              },
              el('span', { className: 'action-invoke-name', text: act.name }),
              act.description
                ? el('span', { className: 'action-invoke-desc', text: act.description })
                : null,
            ),
          ),
        ),
      ),
    );
  }

  container.replaceChildren(
    ...(tierNodes.length > 0
      ? tierNodes
      : [el('p', { className: 'muted-text', text: 'Loading registered Cordon actions...' })]),
  );
}

function renderInvokeResultBox(tone, heading, payload) {
  const box = byId('cordon-invoke-result');
  if (!box) return;
  box.hidden = false;
  box.className = `result-box tone-${tone}`;
  box.replaceChildren(
    el('strong', { text: heading }),
    payload !== undefined && payload !== null
      ? el('pre', { className: 'code-block', text: JSON.stringify(payload, null, 2) })
      : null,
  );
}

async function invokePanelAction(actionDef) {
  const panel = getSelectedPanel();
  if (!panel) {
    showToast('Select a conference panel first.', 'warn');
    return;
  }

  const params = buildDefaultParamsForAction(actionDef.name, panel);
  renderInvokeResultBox('info', `Invoking ${actionDef.name} on ${panel.panel_id}...`, params);

  try {
    const outcome = await apiRequest(`/api/panels/${encodeURIComponent(panel.panel_id)}/invoke`, {
      method: 'POST',
      body: { action: actionDef.name, params },
    });

    const status = outcome && (outcome.status || outcome.outcome);
    if (status === 'consentRequired' || status === 'consent_required') {
      const prompt = normalizePrompt(outcome.prompt);
      renderInvokeResultBox(
        'warn',
        `⏳ L2 Consent Required for ${actionDef.name} — opened Ed25519 HITL approval dialog`,
        prompt,
      );
      await Promise.all([loadConsents(), loadAudit()]);
      openConsentDialog(prompt);
      return;
    }

    if (status === 'completed' || outcome) {
      const seq = outcome.auditSeq ?? outcome.audit_seq;
      const hash = outcome.auditHash ?? outcome.audit_hash;
      const suffix = seq !== undefined ? ` (audit #${seq} · ${shortHash(hash, 10)})` : '';
      renderInvokeResultBox('ok', `✓ Completed ${actionDef.name}${suffix}`, outcome.output ?? outcome);
      showToast(`Executed ${actionDef.name}${suffix}`, 'ok');
      await Promise.all([loadPanels(), loadAudit(), loadSummary()]);
    }
  } catch (err) {
    const isL3 = normalizeRiskTier(actionDef.risk_tier) === 'l3_forbidden' || err.status === 403;
    renderInvokeResultBox(
      'danger',
      isL3
        ? `✕ Cordon Policy Hard-Deny (${actionDef.name}): ${err.message}`
        : `✕ Action failed (${actionDef.name}): ${err.message}`,
      err.data || { status: err.status, error: err.message },
    );
    showToast(
      isL3 ? `Hard-denied ${actionDef.name} (audited in SHA-256 chain).` : `Action failed: ${err.message}`,
      'danger',
    );
    await loadAudit();
  }
}

// ============================================================================
// Panel WebSocket Console (/ws/console/{panel_id}), TPVF Video & Remote Touch
// ============================================================================

function updateWsHud() {
  const pill = byId('ws-state-pill');
  if (pill) {
    const labelMap = {
      connected: '● WS: Connected',
      connecting: '◌ WS: Connecting...',
      disconnected: '○ WS: Disconnected',
      error: '✕ WS: Error',
    };
    pill.textContent = labelMap[state.wsStatus] || `WS: ${state.wsStatus}`;
  }
  const statsPill = byId('frame-stats-pill');
  if (statsPill) {
    const m = state.lastFrameMeta;
    const kb = m.bytes ? `${(m.bytes / 1024).toFixed(1)} KiB` : '0 KiB';
    statsPill.textContent = `${state.frameFps} FPS · ${m.width}x${m.height} · seq ${m.seq} · ${kb}`;
  }
  const touchPill = byId('touch-coords-pill');
  if (touchPill) {
    touchPill.textContent = state.activeTouch
      ? `Touch: (${state.activeTouch.xNorm.toFixed(3)}, ${state.activeTouch.yNorm.toFixed(3)})`
      : 'Touch: idle';
  }
}

function clearLastFrame() {
  if (state.lastFrameBitmap && typeof state.lastFrameBitmap.close === 'function') {
    state.lastFrameBitmap.close();
  }
  state.lastFrameBitmap = null;
  state.lastFrameMeta = { width: 0, height: 0, seq: 0n, bytes: 0, rotation: 0 };
  state.frameFps = 0;
  state.frameCountWindow = 0;
  updateWsHud();
}

function sendWsJson(payload) {
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    setBanner('panel-ws-banner', 'WebSocket is not connected. Click "Reconnect WS".', 'warn');
    showToast('Panel WebSocket is not connected.', 'warn');
    return false;
  }
  state.ws.send(JSON.stringify(payload));
  return true;
}

function connectPanelWebSocket(panelId) {
  if (!state.auth.authenticated) return;
  if (state.wsReconnectTimer) {
    window.clearTimeout(state.wsReconnectTimer);
    state.wsReconnectTimer = null;
  }
  if (state.ws) {
    try {
      state.ws.onclose = null;
      state.ws.onerror = null;
      state.ws.onmessage = null;
      state.ws.close();
    } catch {
      // Ignore
    }
    state.ws = null;
  }

  state.wsPanelId = panelId;
  state.wsStatus = 'connecting';
  updateWsHud();

  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = new WebSocket(`${proto}//${window.location.host}/ws/console/${encodeURIComponent(panelId)}`);
  ws.binaryType = 'arraybuffer';
  state.ws = ws;

  ws.addEventListener('open', () => {
    if (state.ws !== ws) return;
    state.wsStatus = 'connected';
    state.wsReconnectAttempt = 0;
    setBanner('panel-ws-banner', `Connected to Telepane console stream for ${panelId}.`, 'ok');
    updateWsHud();
    redrawPanelCanvas();
  });

  ws.addEventListener('message', (event) => {
    if (state.ws !== ws) return;
    if (event.data instanceof ArrayBuffer) {
      handleInboundTpvfPacket(event.data);
    } else if (typeof event.data === 'string') {
      handleInboundWsJson(event.data);
    }
  });

  ws.addEventListener('error', () => {
    if (state.ws !== ws) return;
    state.wsStatus = 'error';
    updateWsHud();
  });

  ws.addEventListener('close', () => {
    if (state.ws !== ws) return;
    state.wsStatus = 'disconnected';
    state.activeTouch = null;
    updateWsHud();
    redrawPanelCanvas();

    if (state.selectedPanelId === panelId && state.auth.authenticated) {
      const delay = Math.min(8000, 1000 * 2 ** state.wsReconnectAttempt);
      state.wsReconnectAttempt = Math.min(state.wsReconnectAttempt + 1, 4);
      state.wsReconnectTimer = window.setTimeout(() => {
        if (state.selectedPanelId === panelId && state.wsStatus === 'disconnected') {
          connectPanelWebSocket(panelId);
        }
      }, delay);
    }
  });
}

function handleInboundWsJson(raw) {
  let msg;
  try {
    msg = JSON.parse(raw);
  } catch {
    return;
  }
  const panel = getSelectedPanel();
  const type = msg.type;

  if (type === 'panel_state') {
    if (panel) {
      if (typeof msg.online === 'boolean') panel.online = msg.online;
      if (typeof msg.consent_active === 'boolean') panel.consent_active = msg.consent_active;
      if (msg.cast_mode !== undefined) panel.cast_mode = msg.cast_mode;
      if (msg.cast_code !== undefined) panel.cast_code = msg.cast_code;
      if (msg.telemetry && typeof msg.telemetry === 'object') {
        panel.telemetry = { ...(panel.telemetry || {}), ...msg.telemetry };
      }
      renderActivePanelHeader();
      redrawPanelCanvas();
    }
  } else if (type === 'session_update') {
    if (panel && typeof msg.consent_active === 'boolean') {
      panel.consent_active = msg.consent_active;
    } else if (panel && (msg.state === 'active' || msg.decision === 'approved')) {
      panel.consent_active = true;
    } else if (panel && (msg.state === 'revoked' || msg.state === 'closed' || msg.decision === 'revoked')) {
      panel.consent_active = false;
    }
    const detail = msg.detail || msg.reason || msg.state || 'Session updated';
    setBanner('panel-ws-banner', `Session: ${detail}`, panel && panel.consent_active ? 'ok' : 'warn');
    renderActivePanelHeader();
    redrawPanelCanvas();
  } else if (type === 'cast_update') {
    if (panel) {
      if (msg.cast_mode !== undefined) panel.cast_mode = msg.cast_mode;
      if (msg.mode !== undefined) panel.cast_mode = msg.mode;
      if (msg.cast_code !== undefined) panel.cast_code = msg.cast_code;
      renderActivePanelHeader();
    }
    setBanner('panel-ws-banner', msg.detail || msg.reason || `Cast mode: ${msg.cast_mode || msg.mode || 'updated'}`, 'info');
  } else if (type === 'error') {
    const errText = msg.message || msg.error || 'WebSocket panel error';
    setBanner('panel-ws-banner', `✕ ${errText}`, 'danger');
    showToast(errText, 'danger');
  }
}

async function handleInboundTpvfPacket(arrayBuffer) {
  const decoded = decodeTpvfFrame(arrayBuffer);
  if (!decoded.ok) return;
  const { frame } = decoded;
  state.lastFrameMeta = {
    width: frame.width,
    height: frame.height,
    seq: frame.sequence,
    bytes: frame.payload.byteLength,
    rotation: frame.rotation,
  };

  state.frameCountWindow += 1;
  const now = performance.now();
  if (now - state.lastFpsTick >= 1000) {
    state.frameFps = Math.round((state.frameCountWindow * 1000) / (now - state.lastFpsTick));
    state.frameCountWindow = 0;
    state.lastFpsTick = now;
  }
  updateWsHud();

  if (frame.codec !== TPVF_CODEC_JPEG) {
    redrawPanelCanvas();
    return;
  }

  const blob = new Blob([frame.payload], { type: 'image/jpeg' });
  if (typeof createImageBitmap === 'function') {
    try {
      const bitmap = await createImageBitmap(blob);
      if (state.lastFrameBitmap && typeof state.lastFrameBitmap.close === 'function') {
        state.lastFrameBitmap.close();
      }
      state.lastFrameBitmap = bitmap;
      redrawPanelCanvas();
      return;
    } catch {
      // Fall through to object URL Image fallback
    }
  }

  const objectUrl = URL.createObjectURL(blob);
  const img = new Image();
  img.onload = () => {
    URL.revokeObjectURL(objectUrl);
    if (state.lastFrameBitmap && typeof state.lastFrameBitmap.close === 'function') {
      state.lastFrameBitmap.close();
    }
    state.lastFrameBitmap = img;
    redrawPanelCanvas();
  };
  img.onerror = () => URL.revokeObjectURL(objectUrl);
  img.src = objectUrl;
}

function redrawPanelCanvas() {
  const canvas = byId('panel-canvas');
  if (!canvas) return;
  const ctx = canvas.getContext('2d');
  if (!ctx) return;

  const cw = canvas.width;
  const ch = canvas.height;
  ctx.save();
  ctx.fillStyle = '#070b11';
  ctx.fillRect(0, 0, cw, ch);

  const img = state.lastFrameBitmap;
  if (img) {
    const iw = img.width || state.lastFrameMeta.width || cw;
    const ih = img.height || state.lastFrameMeta.height || ch;
    const scale = Math.min(cw / iw, ch / ih);
    const dw = Math.round(iw * scale);
    const dh = Math.round(ih * scale);
    const dx = Math.round((cw - dw) / 2);
    const dy = Math.round((ch - dh) / 2);
    state.lastImageRect = { x: dx, y: dy, w: dw, h: dh };
    ctx.drawImage(img, dx, dy, dw, dh);
  } else {
    state.lastImageRect = { x: 0, y: 0, w: cw, h: ch };
    const panel = getSelectedPanel();

    ctx.strokeStyle = '#182232';
    ctx.lineWidth = 1;
    for (let x = 40; x < cw; x += 40) {
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, ch);
      ctx.stroke();
    }
    for (let y = 40; y < ch; y += 40) {
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(cw, y);
      ctx.stroke();
    }

    ctx.fillStyle = '#e6edf7';
    ctx.font = '600 24px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
    ctx.textAlign = 'center';
    ctx.fillText(
      panel ? `${panel.room_name || panel.panel_id} — Telepane Display Stage` : 'Workdeck Conference Panel Stage',
      cw / 2,
      ch / 2 - 26,
    );

    ctx.fillStyle = '#9aa7ba';
    ctx.font = '400 15px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
    const subline =
      state.wsStatus === 'connected'
        ? 'Connected via WebSocket. Click "Approve Demo Consent" or "Cast Demo Slide" to stream TPVF frames.'
        : 'Waiting for WebSocket stream (/ws/console/{panel_id})...';
    ctx.fillText(subline, cw / 2, ch / 2 + 10);

    if (panel && panel.cast_code) {
      ctx.fillStyle = '#6ba1ff';
      ctx.font = '700 18px ui-monospace, Menlo, Consolas, monospace';
      ctx.fillText(`Cast Code: ${panel.cast_code}`, cw / 2, ch / 2 + 48);
    }
  }

  if (state.activeTouch) {
    const r = state.lastImageRect;
    const tx = r.x + state.activeTouch.xNorm * r.w;
    const ty = r.y + state.activeTouch.yNorm * r.h;

    ctx.beginPath();
    ctx.arc(tx, ty, 18, 0, Math.PI * 2);
    ctx.fillStyle = 'rgba(93, 228, 188, 0.25)';
    ctx.fill();
    ctx.lineWidth = 2.5;
    ctx.strokeStyle = '#5de4bc';
    ctx.stroke();

    ctx.beginPath();
    ctx.arc(tx, ty, 4, 0, Math.PI * 2);
    ctx.fillStyle = '#5de4bc';
    ctx.fill();
  }

  ctx.restore();
}

function pointerEventToNormalized(event, canvas) {
  const rect = canvas.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  const cx = ((event.clientX - rect.left) / rect.width) * canvas.width;
  const cy = ((event.clientY - rect.top) / rect.height) * canvas.height;
  const imgRect = state.lastImageRect;
  const xNorm = Math.min(1, Math.max(0, (cx - imgRect.x) / Math.max(1, imgRect.w)));
  const yNorm = Math.min(1, Math.max(0, (cy - imgRect.y) / Math.max(1, imgRect.h)));
  return { xNorm, yNorm };
}

function sendTouchEvent(action, event, coords) {
  const panel = getSelectedPanel();
  if (!panel || !panel.consent_active) {
    if (action === 'down') {
      setBanner(
        'panel-ws-banner',
        '🔒 Remote touch is fail-closed prior to explicit consent. Click "Approve Demo Consent" or "Request Consent".',
        'warn',
      );
    }
    return;
  }
  sendWsJson({
    type: 'touch_event',
    action,
    pointer_id: event.pointerId % 10,
    x_norm: Number(coords.xNorm.toFixed(4)),
    y_norm: Number(coords.yNorm.toFixed(4)),
    pressure: action === 'up' || action === 'cancel' ? 0.0 : Math.max(0.1, event.pressure || 1.0),
  });
}

function initCanvasPointerInput() {
  const canvas = byId('panel-canvas');
  if (!canvas) return;

  canvas.addEventListener('pointerdown', (event) => {
    if (event.button !== 0 && event.pointerType === 'mouse') return;
    const coords = pointerEventToNormalized(event, canvas);
    if (!coords) return;
    try {
      canvas.setPointerCapture(event.pointerId);
    } catch {
      // Ignore
    }
    state.activeTouch = { pointerId: event.pointerId, ...coords };
    updateWsHud();
    redrawPanelCanvas();
    sendTouchEvent('down', event, coords);
  });

  canvas.addEventListener('pointermove', (event) => {
    if (!state.activeTouch || state.activeTouch.pointerId !== event.pointerId) return;
    const coords = pointerEventToNormalized(event, canvas);
    if (!coords) return;
    state.activeTouch = { pointerId: event.pointerId, ...coords };
    updateWsHud();
    redrawPanelCanvas();
    const now = performance.now();
    if (now - state.lastMoveSentAt >= 32) {
      state.lastMoveSentAt = now;
      sendTouchEvent('move', event, coords);
    }
  });

  const endTouch = (action) => (event) => {
    if (!state.activeTouch || state.activeTouch.pointerId !== event.pointerId) return;
    const coords = pointerEventToNormalized(event, canvas) || state.activeTouch;
    sendTouchEvent(action, event, coords);
    state.activeTouch = null;
    updateWsHud();
    redrawPanelCanvas();
  };

  canvas.addEventListener('pointerup', endTouch('up'));
  canvas.addEventListener('pointercancel', endTouch('cancel'));
}

// ============================================================================
// Wireless Cast TO Panel (Outbound Canonical 40-byte TPVF JPEG Frames)
// ============================================================================

function ensureOffscreenCanvas(width = 960, height = 540) {
  if (!state.offscreenCanvas) {
    state.offscreenCanvas = document.createElement('canvas');
    state.offscreenCtx = state.offscreenCanvas.getContext('2d');
  }
  if (state.offscreenCanvas.width !== width || state.offscreenCanvas.height !== height) {
    state.offscreenCanvas.width = width;
    state.offscreenCanvas.height = height;
  }
  return { canvas: state.offscreenCanvas, ctx: state.offscreenCtx };
}

function canvasToBlob(canvas, quality) {
  return new Promise((resolve) => {
    canvas.toBlob((blob) => resolve(blob), 'image/jpeg', quality);
  });
}

async function encodeCanvasToTpvfBytes(canvas) {
  for (const q of [0.72, 0.54, 0.36]) {
    const blob = await canvasToBlob(canvas, q);
    if (!blob) continue;
    const buf = await blob.arrayBuffer();
    if (buf.byteLength > 0 && buf.byteLength <= TPVF_MAX_PAYLOAD_BYTES) {
      return new Uint8Array(buf);
    }
  }
  return null;
}

async function sendOffscreenCanvasAsTpvf(canvas) {
  if (state.castBusy) return;
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) return;
  if (state.ws.bufferedAmount > 1024 * 1024) return;

  state.castBusy = true;
  try {
    const jpegBytes = await encodeCanvasToTpvfBytes(canvas);
    if (!jpegBytes) return;
    const seq = state.castSeq;
    state.castSeq += 1n;
    const tsUs = BigInt(Date.now()) * 1000n;
    const packet = encodeTpvfFrame({
      codec: TPVF_CODEC_JPEG,
      rotation: 0,
      keyframe: true,
      displayId: 0,
      sequence: seq,
      timestampUs: tsUs,
      width: canvas.width,
      height: canvas.height,
      payloadBytes: jpegBytes,
    });
    state.ws.send(packet);
  } finally {
    state.castBusy = false;
  }
}

const DEMO_SLIDES = [
  {
    kicker: 'SLIDE 1 / 4 · WORKDECK WIRELESS CAST (TPVF)',
    title: 'Agent-Native Office & Conference Panel Ops',
    bullets: [
      'Clean-room MIT OR Apache-2.0 stack built on wkoa/trestle',
      'Live 40-byte canonical TPVF binary JPEG stream over WebSocket',
      'Zero GPL FFmpeg / zero x264 — pure Browser Canvas + Android MediaCodec',
      'End-to-end cryptographic trust boundary kept exclusively in Rust',
    ],
    accent: '#6ba1ff',
  },
  {
    kicker: 'SLIDE 2 / 4 · CORDON CAPABILITY BUS',
    title: 'Deterministic L0–L3 Risk Tier Policy Matrix',
    bullets: [
      'L0 Read-Only: panel telemetry, diagnostics, workspace summary (auto-audited)',
      'L1 Reversible: volume, HDMI input switch, tasks, docs, meeting scheduling',
      'L2 Human Consent: reboot, kiosk mode, OTA — Ed25519 HITL approval ticket',
      'L3 Forbidden: factory reset & destructive wipes hard-denied fail-closed',
    ],
    accent: '#ffc466',
  },
  {
    kicker: 'SLIDE 3 / 4 · WEIR ZERO-TRUST ANDROID OTA',
    title: 'Cryptographically Verified Silent APK Updates',
    bullets: [
      'Strict Ed25519 signature check over domain-separated v2 canonical bytes',
      'Pinned release channel enforcement prevents nightly-to-stable downgrade',
      'Monotonic Android versionCode + SemVer + min_sdk compatibility floor',
      'Pinned APK signing certificate SHA-256 verified prior to PackageInstaller',
    ],
    accent: '#5de4bc',
  },
  {
    kicker: 'SLIDE 4 / 4 · TELEPANE SAFE INPUT & AUDIT',
    title: 'Fail-Closed Remote Control & Tamper-Evident Logs',
    bullets: [
      'Touch & hardware actions blocked until explicit operator/room consent',
      'SafeInputDispatcher cancels all active pointers automatically on drop',
      'Every action, approval, and denial commits to a SHA-256 hash chain',
      'Waybook Living SOPs pause at human_gate checkpoints with full traces',
    ],
    accent: '#ff8297',
  },
];

function drawDemoSlideOnCanvas(canvas, ctx) {
  const slide = DEMO_SLIDES[state.castSlideIndex % DEMO_SLIDES.length];
  const panel = getSelectedPanel();
  const presenter = byId('cast-presenter-name').value.trim() || 'Alice (Workdeck)';
  const w = canvas.width;
  const h = canvas.height;

  ctx.fillStyle = '#0e1522';
  ctx.fillRect(0, 0, w, h);

  ctx.fillStyle = slide.accent;
  ctx.fillRect(0, 0, w, 8);

  ctx.fillStyle = '#152033';
  ctx.fillRect(48, 48, w - 96, h - 96);
  ctx.strokeStyle = '#2a3c59';
  ctx.lineWidth = 2;
  ctx.strokeRect(48, 48, w - 96, h - 96);

  ctx.fillStyle = slide.accent;
  ctx.font = '700 15px ui-monospace, Menlo, Consolas, monospace';
  ctx.textAlign = 'left';
  ctx.fillText(slide.kicker, 84, 102);

  ctx.fillStyle = '#f1f5fb';
  ctx.font = '700 32px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
  ctx.fillText(slide.title, 84, 152);

  ctx.fillStyle = '#2a3c59';
  ctx.fillRect(84, 174, w - 168, 2);

  ctx.font = '400 20px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
  let y = 224;
  for (const line of slide.bullets) {
    ctx.fillStyle = slide.accent;
    ctx.beginPath();
    ctx.arc(96, y - 7, 5, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#d7e2f2';
    ctx.fillText(line, 118, y);
    y += 50;
  }

  ctx.fillStyle = '#0b111c';
  ctx.fillRect(49, h - 102, w - 98, 53);
  ctx.fillStyle = '#9aa7ba';
  ctx.font = '600 14px ui-monospace, Menlo, Consolas, monospace';
  const room = panel ? panel.room_name || panel.panel_id : 'Conference Panel';
  const nowStr = new Date().toLocaleTimeString();
  ctx.fillText(`ROOM: ${room}   |   PRESENTER: ${presenter}`, 84, h - 70);
  ctx.textAlign = 'right';
  ctx.fillStyle = slide.accent;
  ctx.fillText(`TPVF SEQ #${state.castSeq} · ${nowStr}`, w - 84, h - 70);
  ctx.textAlign = 'left';
}

function updateCastButtons() {
  const casting = state.castMode !== null;
  const demoMode = state.castMode === 'demo';
  byId('cast-stop-btn').hidden = !casting;
  byId('cast-prev-slide-btn').hidden = !demoMode;
  byId('cast-next-slide-btn').hidden = !demoMode;
}

async function startScreenCast() {
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    showToast('Connect to a panel WebSocket before starting wireless cast.', 'warn');
    return;
  }
  if (!navigator.mediaDevices || typeof navigator.mediaDevices.getDisplayMedia !== 'function') {
    showToast('getDisplayMedia() unavailable — starting Built-in Demo Slide cast instead.', 'warn');
    startDemoSlideCast();
    return;
  }

  stopWirelessCast(false);
  const presenter = byId('cast-presenter-name').value.trim() || 'Alice (Workdeck)';
  try {
    const stream = await navigator.mediaDevices.getDisplayMedia({
      video: { frameRate: { ideal: 8, max: 12 }, width: { max: 1280 }, height: { max: 720 } },
      audio: false,
    });
    const video = document.createElement('video');
    video.srcObject = stream;
    video.muted = true;
    await video.play();

    state.castMode = 'screen';
    state.castStream = stream;
    state.castVideoEl = video;
    updateCastButtons();

    sendWsJson({ type: 'start_cast', presenter_name: presenter });
    setBanner('panel-ws-banner', `Wireless screen cast active (TPVF JPEG) as ${presenter}.`, 'ok');

    const [track] = stream.getVideoTracks();
    if (track) {
      track.addEventListener('ended', () => stopWirelessCast(true, 'Browser screen share ended'));
    }

    const pushScreenFrame = async () => {
      if (state.castMode !== 'screen' || !state.castVideoEl) return;
      const vw = state.castVideoEl.videoWidth || 960;
      const vh = state.castVideoEl.videoHeight || 540;
      const scale = Math.min(1, 960 / vw, 540 / vh);
      const cw = Math.max(320, Math.round(vw * scale));
      const ch = Math.max(180, Math.round(vh * scale));
      const { canvas, ctx } = ensureOffscreenCanvas(cw, ch);
      ctx.drawImage(state.castVideoEl, 0, 0, cw, ch);
      await sendOffscreenCanvasAsTpvf(canvas);
    };

    await pushScreenFrame();
    state.castTimer = window.setInterval(pushScreenFrame, 160);
  } catch (err) {
    showToast(`Screen cast cancelled or unavailable: ${err.message}`, 'warn');
  }
}

async function startDemoSlideCast() {
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    showToast('Connect to a panel WebSocket before casting demo slides.', 'warn');
    return;
  }
  stopWirelessCast(false);

  const presenter = byId('cast-presenter-name').value.trim() || 'Alice (Workdeck)';
  state.castMode = 'demo';
  updateCastButtons();

  sendWsJson({ type: 'start_cast', presenter_name: presenter });
  setBanner('panel-ws-banner', `Casting Demo Slide Deck (TPVF binary JPEG) as ${presenter}.`, 'ok');

  const pushDemoSlide = async () => {
    if (state.castMode !== 'demo') return;
    const { canvas, ctx } = ensureOffscreenCanvas(960, 540);
    drawDemoSlideOnCanvas(canvas, ctx);
    await sendOffscreenCanvasAsTpvf(canvas);
  };

  await pushDemoSlide();
  state.castTimer = window.setInterval(pushDemoSlide, 700);
}

function stopWirelessCast(notifyServer = true, reason = 'Presenter stopped wireless cast') {
  if (state.castTimer) {
    window.clearInterval(state.castTimer);
    state.castTimer = null;
  }
  if (state.castStream) {
    for (const track of state.castStream.getTracks()) track.stop();
    state.castStream = null;
  }
  state.castVideoEl = null;
  const wasActive = state.castMode !== null;
  state.castMode = null;
  updateCastButtons();

  if (notifyServer && wasActive) {
    sendWsJson({ type: 'stop_cast', reason });
    setBanner('panel-ws-banner', `Wireless cast stopped: ${reason}`, 'info');
  }
}

// ============================================================================
// Weir Android APK OTA Verifier
// ============================================================================

async function loadOtaDemoManifest() {
  try {
    const data = await apiRequest('/api/ota/demo-manifest');
    const signedManifest = data.signed_manifest || data;
    byId('ota-manifest-json').value = JSON.stringify(signedManifest, null, 2);

    const artifacts = (signedManifest.manifest && signedManifest.manifest.artifacts) || [];
    const androidArt = artifacts.find((a) => a.target_os === 'android' && a.android) || artifacts[0];
    const androidMeta = androidArt && androidArt.android;

    byId('ota-current-version').value =
      data.current_version ||
      (signedManifest.manifest && signedManifest.manifest.min_compatible_version) ||
      '2.0.0';
    byId('ota-current-code').value = String(
      data.current_version_code ??
        (androidMeta && androidMeta.version_code > 1 ? androidMeta.version_code - 1 : 200),
    );
    byId('ota-device-sdk').value = String(data.device_sdk ?? (androidMeta ? androidMeta.min_sdk : 34));
    byId('ota-package-name').value =
      data.expected_package_name ||
      (androidMeta && androidMeta.package_name) ||
      'org.workdeck.panelagent';
    byId('ota-cert-pin').value =
      data.pinned_signing_cert_sha256 ||
      (androidMeta && androidMeta.signing_cert_sha256) ||
      '';

    state.otaDemoLoaded = true;
    showToast('Loaded live Ed25519-signed Weir Android APK demo manifest.', 'ok');
  } catch (err) {
    showToast(`Failed to load demo OTA manifest: ${err.message}`, 'danger');
  }
}

async function runOtaVerification() {
  const resultBox = byId('ota-verify-result');
  let signedManifest;
  try {
    signedManifest = JSON.parse(byId('ota-manifest-json').value);
  } catch (err) {
    resultBox.hidden = false;
    resultBox.className = 'result-box tone-danger';
    resultBox.textContent = `✕ Invalid JSON in Signed Manifest field: ${err.message}`;
    return;
  }

  const payload = {
    signed_manifest: signedManifest,
    current_version: byId('ota-current-version').value.trim(),
    current_version_code: Number.parseInt(byId('ota-current-code').value, 10),
    device_sdk: Number.parseInt(byId('ota-device-sdk').value, 10),
    expected_package_name: byId('ota-package-name').value.trim(),
    pinned_signing_cert_sha256: byId('ota-cert-pin').value.trim(),
  };

  try {
    const res = await apiRequest('/api/ota/verify', { method: 'POST', body: payload });
    const ok = res && (res.verified === true || res.valid === true || res.ok === true);
    resultBox.hidden = false;
    resultBox.className = `result-box ${ok ? 'tone-ok' : 'tone-danger'}`;
    resultBox.replaceChildren(
      el('strong', {
        text: ok
          ? '✓ Weir OTA Verification Passed (Ed25519 + Channel + Anti-Downgrade + Cert Pin)'
          : `✕ Weir OTA Verification Rejected: ${res.error || res.reason || 'Policy failure'}`,
      }),
      el('pre', { className: 'code-block', text: JSON.stringify(res, null, 2) }),
    );
    showToast(ok ? 'Weir OTA manifest verified.' : 'Weir OTA manifest rejected.', ok ? 'ok' : 'danger');
  } catch (err) {
    resultBox.hidden = false;
    resultBox.className = 'result-box tone-danger';
    resultBox.replaceChildren(
      el('strong', { text: `✕ Weir OTA Verification Blocked (Fail-Closed): ${err.message}` }),
      err.data ? el('pre', { className: 'code-block', text: JSON.stringify(err.data, null, 2) }) : null,
    );
    showToast(`Weir OTA rejected: ${err.message}`, 'danger');
  }
}

function initPanelsHandlers() {
  initCanvasPointerInput();

  byId('cast-presenter-name').addEventListener('input', (e) => {
    e.target.dataset.userEdited = 'true';
  });

  byId('panels-refresh-btn').addEventListener('click', () => {
    Promise.all([loadPanels(), loadActions()]);
  });

  byId('ws-connect-btn').addEventListener('click', () => {
    if (state.selectedPanelId) connectPanelWebSocket(state.selectedPanelId);
  });

  byId('ws-request-consent-btn').addEventListener('click', () => {
    sendWsJson({
      type: 'request_consent',
      mode: 'remote_control',
      reason: 'Workdeck remote conference panel operator session',
    });
  });

  byId('ws-approve-demo-btn').addEventListener('click', () => {
    sendWsJson({ type: 'approve_demo_consent' });
  });

  byId('ws-revoke-btn').addEventListener('click', () => {
    stopWirelessCast(false);
    sendWsJson({ type: 'revoke_session', reason: 'Operator ended remote panel session' });
  });

  byId('cast-screen-btn').addEventListener('click', startScreenCast);
  byId('cast-demo-btn').addEventListener('click', startDemoSlideCast);
  byId('cast-stop-btn').addEventListener('click', () => stopWirelessCast(true));

  byId('cast-prev-slide-btn').addEventListener('click', async () => {
    state.castSlideIndex = (state.castSlideIndex - 1 + DEMO_SLIDES.length) % DEMO_SLIDES.length;
    if (state.castMode === 'demo') {
      const { canvas, ctx } = ensureOffscreenCanvas(960, 540);
      drawDemoSlideOnCanvas(canvas, ctx);
      await sendOffscreenCanvasAsTpvf(canvas);
    }
  });

  byId('cast-next-slide-btn').addEventListener('click', async () => {
    state.castSlideIndex = (state.castSlideIndex + 1) % DEMO_SLIDES.length;
    if (state.castMode === 'demo') {
      const { canvas, ctx } = ensureOffscreenCanvas(960, 540);
      drawDemoSlideOnCanvas(canvas, ctx);
      await sendOffscreenCanvasAsTpvf(canvas);
    }
  });

  for (const btn of document.querySelectorAll('.hw-action-btn')) {
    btn.addEventListener('click', () => {
      const action = btn.dataset.hwAction;
      if (!action) return;
      const panel = getSelectedPanel();
      if (!panel || !panel.consent_active) {
        setBanner(
          'panel-ws-banner',
          '🔒 Hardware actions require active session consent. Click "Approve Demo Consent" or "Request Consent".',
          'warn',
        );
        return;
      }
      sendWsJson({ type: 'system_action', action });
    });
  }

  byId('panel-text-form').addEventListener('submit', (e) => {
    e.preventDefault();
    const input = byId('panel-text-input');
    const text = input.value;
    if (!text) return;
    const panel = getSelectedPanel();
    if (!panel || !panel.consent_active) {
      setBanner('panel-ws-banner', '🔒 Text input requires active session consent.', 'warn');
      return;
    }
    if (sendWsJson({ type: 'text_sequence', text })) input.value = '';
  });

  byId('ota-load-demo-btn').addEventListener('click', loadOtaDemoManifest);

  byId('ota-verify-form').addEventListener('submit', (e) => {
    e.preventDefault();
    runOtaVerification();
  });

  byId('ota-tamper-downgrade-btn').addEventListener('click', async () => {
    if (!byId('ota-manifest-json').value.trim()) await loadOtaDemoManifest();
    byId('ota-current-code').value = '999999';
    byId('ota-current-version').value = '9.9.9';
    await runOtaVerification();
  });

  byId('ota-tamper-cert-btn').addEventListener('click', async () => {
    if (!byId('ota-manifest-json').value.trim()) await loadOtaDemoManifest();
    byId('ota-cert-pin').value = '0'.repeat(64);
    await runOtaVerification();
  });

  initProvisionDialogHandlers();
}

// ============================================================================
// Android Conference Panel Provisioning Bundle Generator (#provision-dialog)
// ============================================================================

function normalizeProvisionServerUrl(rawUrl, allowLocalWs) {
  const trimmed = String(rawUrl || '').trim().replace(/\/+$/, '');
  if (!trimmed) return '';
  if (trimmed.startsWith('https://')) {
    return `wss://${trimmed.slice('https://'.length)}`;
  }
  if (trimmed.startsWith('http://')) {
    return allowLocalWs || /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])(?::|\/|$)/i.test(trimmed)
      ? `ws://${trimmed.slice('http://'.length)}`
      : `wss://${trimmed.slice('http://'.length)}`;
  }
  return trimmed;
}

function openProvisionDialog() {
  const dialog = byId('provision-dialog');
  if (!dialog) return;

  const panel = getSelectedPanel();
  byId('provision-panel-id').value = (panel && panel.panel_id) || 'panel-room-401';
  byId('provision-room-name').value = (panel && panel.room_name) || 'Conference Room 401';
  byId('provision-server-url').value = window.location.origin;
  byId('provision-ota-channel').value = 'stable';
  byId('provision-allow-local-ws').checked = window.location.protocol === 'http:';
  setBanner('provision-error-banner', '');
  byId('provision-result-wrap').hidden = true;
  state.lastProvisionResult = null;

  dialog.returnValue = '';
  if (!dialog.open) {
    dialog.showModal();
  }
}

function initProvisionDialogHandlers() {
  const dialog = byId('provision-dialog');
  const openBtn = byId('panel-provision-btn');
  if (!dialog || !openBtn) return;

  openBtn.addEventListener('click', openProvisionDialog);

  dialog.addEventListener('close', () => {
    dialog.returnValue = '';
    setBanner('provision-error-banner', '');
    flushDeferredToasts();
  });

  byId('provision-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('provision-error-banner', '');

    const panelId = byId('provision-panel-id').value.trim();
    const roomName = byId('provision-room-name').value.trim();
    const rawServerUrl = byId('provision-server-url').value.trim();
    const otaChannel = byId('provision-ota-channel').value.trim() || 'stable';
    const allowLocalWs = Boolean(byId('provision-allow-local-ws').checked);
    const serverUrl = normalizeProvisionServerUrl(rawServerUrl, allowLocalWs);

    try {
      const res = await apiRequest('/api/panels/provisioning-bundle', {
        method: 'POST',
        body: {
          panel_id: panelId,
          room_name: roomName,
          server_url: serverUrl || undefined,
          ota_channel: otaChannel,
        },
      });
      const baseBundle = (res && res.bundle) || {};
      const ota = baseBundle.ota || {};
      const fullBundle = {
        ...baseBundle,
        ota_public_key_hex: ota.verifying_key_hex || '',
        pinned_cert_sha256: ota.pinned_signing_cert_sha256 || '',
        allow_local_dev_ws: allowLocalWs,
      };
      const jsonText = JSON.stringify(fullBundle, null, 2);
      const adbText = (res && res.adb_command) || '';

      state.lastProvisionResult = { jsonText, adbText };
      byId('provision-json-output').textContent = jsonText;
      byId('provision-adb-output').textContent = adbText;
      byId('provision-result-wrap').hidden = false;
    } catch (err) {
      setBanner('provision-error-banner', err.message, 'danger');
    }
  });

  byId('provision-copy-json-btn').addEventListener('click', () => {
    if (state.lastProvisionResult && state.lastProvisionResult.jsonText) {
      copyText(state.lastProvisionResult.jsonText, t('provision.jsonLabel'));
    }
  });

  byId('provision-copy-adb-btn').addEventListener('click', () => {
    if (state.lastProvisionResult && state.lastProvisionResult.adbText) {
      copyText(state.lastProvisionResult.adbText, t('provision.adbLabel'));
    }
  });
}

// ============================================================================
// VIEW 7: AI COPILOT, MCP GATEWAY, LIVING SOPS & SHA-256 AUDIT CHAIN
// ============================================================================

async function loadCopilotStatus() {
  try {
    const data = await apiRequest('/api/copilot/status');
    state.copilotStatus = {
      llm_enabled: Boolean(data && data.llm_enabled),
      provider_name: (data && data.provider_name) || '',
      model: (data && data.model) || '',
    };
    renderCopilotEngineBadge();
  } catch {
    // Keep default deterministic engine display on error
  }
}

function renderCopilotEngineBadge() {
  const badge = byId('copilot-engine-badge');
  if (!badge) return;
  if (state.copilotStatus && state.copilotStatus.llm_enabled) {
    const modelLabel = state.copilotStatus.model || state.copilotStatus.provider_name || 'LLM';
    badge.className = 'status-pill status-ok';
    badge.textContent = `${t('copilot.engineLlmPrefix')} · ${modelLabel}`;
  } else {
    badge.className = 'status-pill status-info';
    badge.textContent = t('copilot.engineDeterministic');
  }
}

function renderCopilotEnginePill(engine) {
  if (!engine) return null;
  if (engine === 'llm') {
    return el('span', { className: 'status-pill status-ok', text: t('copilot.pillLlm') });
  }
  if (engine === 'deterministic_fallback') {
    return el('span', { className: 'status-pill status-warn', text: t('copilot.pillFallback') });
  }
  return el('span', { className: 'badge-neutral mono', text: t('copilot.pillDeterministic') });
}

function renderCopilotView() {
  renderCopilotEngineBadge();
  const endpointEl = byId('mcp-endpoint-url');
  if (endpointEl) {
    endpointEl.textContent = `POST ${window.location.origin}/api/mcp`;
  }

  const stream = byId('copilot-messages');
  if (state.copilotHistory.length === 0) {
    stream.replaceChildren(
      el(
        'div',
        { className: 'copilot-bubble role-assistant' },
        el('strong', { text: 'Workdeck Copilot' }),
        el('p', { text: t('copilot.welcome') }),
      ),
    );
    return;
  }

  stream.replaceChildren(
    ...state.copilotHistory.map((item) => {
      if (item.role === 'user') {
        return el(
          'div',
          { className: 'copilot-bubble role-user' },
          el('strong', { text: resolveUserName(currentUser() && currentUser().id) || 'You' }),
          el('p', { text: item.text }),
        );
      }

      const r = item.response || {};
      const statusTone =
        r.status === 'completed'
          ? 'status-ok'
          : r.status === 'consent_required' || r.status === 'sop_started'
            ? 'status-warn'
            : r.status === 'denied'
              ? 'status-danger'
              : 'status-neutral';

      return el(
        'div',
        { className: 'copilot-bubble role-assistant' },
        el(
          'div',
          { className: 'message-meta' },
          el('strong', { text: 'Workdeck Copilot' }),
          el(
            'div',
            { className: 'btn-group' },
            renderCopilotEnginePill(r.engine),
            r.action_invoked ? el('span', { className: 'badge-neutral mono', text: r.action_invoked }) : null,
            el('span', { className: `status-pill ${statusTone}`, text: r.status || 'info' }),
            r.audit_seq !== undefined && r.audit_seq !== null
              ? el('span', { className: 'badge-neutral mono', text: `audit #${r.audit_seq}` })
              : null,
          ),
        ),
        el('p', { className: 'message-body', text: r.reply || '' }),
        r.card ? renderInteractiveCard(r.card) : null,
        r.pending_consent
          ? el('button', {
              type: 'button',
              className: 'btn btn-primary btn-xs',
              text: t('approvals.reviewSignBtn'),
              onClick: () => openConsentDialog(r.pending_consent),
            })
          : null,
        r.data
          ? el(
              'details',
              null,
              el('summary', { className: 'muted-text', text: 'Structured JSON output' }),
              el('pre', { className: 'code-block', text: JSON.stringify(r.data, null, 2) }),
            )
          : null,
      );
    }),
  );
  stream.scrollTop = stream.scrollHeight;
}

async function sendCopilotPrompt(prompt) {
  const clean = prompt.trim();
  if (!clean) return;

  state.copilotHistory.push({ role: 'user', text: clean });
  renderCopilotView();

  try {
    const reply = await apiRequest('/api/copilot/chat', {
      method: 'POST',
      body: { prompt: clean },
    });
    state.copilotHistory.push({ role: 'assistant', response: reply });
    renderCopilotView();

    if (reply && reply.status === 'consent_required' && reply.pending_consent) {
      await Promise.all([loadConsents(), loadAudit(), loadMessages()]);
      openConsentDialog(reply.pending_consent);
    } else {
      await Promise.all([
        loadTasks(),
        loadDocs(),
        loadCalendarEvents(),
        loadSops(),
        loadAudit(),
        loadSummary(),
        isOperatorOrAdmin() ? loadInfraData() : Promise.resolve(),
      ]);
    }
  } catch (err) {
    state.copilotHistory.push({
      role: 'assistant',
      response: { status: 'denied', reply: `Error: ${err.message}` },
    });
    renderCopilotView();
    showToast(`Copilot error: ${err.message}`, 'danger');
  }
}

async function probeMcpTools() {
  const out = byId('mcp-probe-output');
  out.hidden = false;
  out.textContent = 'Calling POST /api/mcp (tools/list)...';
  try {
    const rpcPayload = JSON.stringify({
      jsonrpc: '2.0',
      id: 1,
      method: 'tools/list',
      params: {},
    });
    const res = await apiRequest('/api/mcp', {
      method: 'POST',
      rawBody: rpcPayload,
    });
    const tools = (res && res.result && res.result.tools) || [];
    const summary = tools.map((tool) => ({ name: tool.name, description: tool.description }));
    out.textContent = JSON.stringify({ tool_count: summary.length, tools: summary }, null, 2);
  } catch (err) {
    out.textContent = `MCP probe error: ${err.message}`;
  }
}

async function loadSops() {
  try {
    const [sopsData, pendingData] = await Promise.all([
      apiRequest('/api/sops'),
      apiRequest('/api/sop/pending'),
    ]);
    state.sops = extractList(sopsData, ['sops', 'items']);
    state.sopPending = extractList(pendingData, ['pending', 'runs', 'checkpoints', 'items']);
    renderSopsView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load Waybook SOPs: ${err.message}`, 'danger');
  }
}

async function loadAudit() {
  try {
    const data = await apiRequest('/api/audit');
    state.auditEntries = extractList(data, ['entries', 'audit', 'items']);
    if (typeof data.valid === 'boolean') state.auditVerified = data.valid;
    renderAuditTable();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load audit chain: ${err.message}`, 'danger');
  }
}

function formatAdminAuditSummary(data) {
  const cordon = (data && data.cordon_audit) || {};
  const anchor = (data && data.authority_anchor) || {};
  const cordonValid = Boolean(cordon.valid);
  const totalEntries = cordon.total_entries ?? 0;
  const headPart = cordon.head_hash ? ` · ${shortHash(cordon.head_hash, 14)}` : '';
  const anchorSummary = !anchor.configured
    ? state.lang === 'zh'
      ? '独立锚点未配置'
      : 'Detached anchor unconfigured'
    : anchor.all_valid
      ? state.lang === 'zh'
        ? `独立锚点全部有效（${anchor.scope_count ?? 0} 作用域 / ${anchor.total_records ?? 0} 条记录）`
        : `Detached anchor valid (${anchor.scope_count ?? 0} scopes / ${anchor.total_records ?? 0} records)`
      : state.lang === 'zh'
        ? `独立锚点校验异常（${anchor.scope_count ?? 0} 作用域）`
        : `Detached anchor verification FAILED (${anchor.scope_count ?? 0} scopes)`;

  const allOk = cordonValid && (!anchor.configured || Boolean(anchor.all_valid));
  const cordonMsg = cordonValid
    ? state.lang === 'zh'
      ? `✓ Cordon SHA-256 哈希链通过（${totalEntries} 条${headPart}）· ${anchorSummary}`
      : `✓ Cordon SHA-256 chain valid (${totalEntries} entries${headPart}) · ${anchorSummary}`
    : state.lang === 'zh'
      ? `✕ Cordon SHA-256 哈希链校验失败${cordon.broken_at_index != null ? `（位置 #${cordon.broken_at_index}）` : ''}${cordon.error ? `：${cordon.error}` : ''} · ${anchorSummary}`
      : `✕ Cordon SHA-256 chain FAILED${cordon.broken_at_index != null ? ` (at #${cordon.broken_at_index})` : ''}${cordon.error ? `: ${cordon.error}` : ''} · ${anchorSummary}`;
  return { allOk, cordonValid, cordonMsg };
}

function renderAdminAuditSection() {
  const badge = byId('admin-audit-badge');
  const cordonEl = byId('admin-audit-cordon-status');
  const headEl = byId('admin-audit-cordon-head');
  const anchorEl = byId('admin-audit-anchor-status');
  const statsEl = byId('admin-audit-anchor-stats');
  const verifiedAtEl = byId('admin-audit-verified-at');
  const scopesWrap = byId('admin-audit-scopes');
  if (!badge || !cordonEl || !headEl || !anchorEl || !statsEl || !verifiedAtEl || !scopesWrap) {
    return;
  }

  const report = state.adminAuditReport;
  if (!report) {
    badge.className = 'badge-neutral';
    badge.textContent = t('adminAudit.unverified');
    cordonEl.textContent = '—';
    headEl.textContent = '—';
    headEl.title = '';
    anchorEl.textContent = '—';
    statsEl.textContent = '—';
    verifiedAtEl.textContent = '—';
    scopesWrap.replaceChildren();
    scopesWrap.hidden = true;
    return;
  }

  const cordon = report.cordon_audit || {};
  const anchor = report.authority_anchor || {};
  const cordonValid = Boolean(cordon.valid);
  const anchorConfigured = Boolean(anchor.configured);
  const anchorOk = !anchorConfigured || Boolean(anchor.all_valid);
  const allOk = cordonValid && anchorOk;

  badge.className = allOk ? 'status-pill status-ok' : 'status-pill status-danger';
  badge.textContent = allOk
    ? state.lang === 'zh'
      ? '校验通过'
      : 'Verified'
    : state.lang === 'zh'
      ? '校验异常'
      : 'Failed';

  const cordonDetail = cordonValid
    ? state.lang === 'zh'
      ? `有效 · 共 ${cordon.total_entries ?? 0} 条记录`
      : `Valid · ${cordon.total_entries ?? 0} entries`
    : state.lang === 'zh'
      ? `失败${cordon.broken_at_index != null ? ` · 断裂点 #${cordon.broken_at_index}` : ''}${cordon.error ? ` · ${cordon.error}` : ''}`
      : `Invalid${cordon.broken_at_index != null ? ` · broken at #${cordon.broken_at_index}` : ''}${cordon.error ? ` · ${cordon.error}` : ''}`;
  cordonEl.replaceChildren(
    el('span', {
      className: `status-pill ${cordonValid ? 'status-ok' : 'status-danger'}`,
      text: cordonDetail,
    }),
  );

  const headHash = cordon.head_hash ? String(cordon.head_hash) : '';
  headEl.textContent = headHash ? shortHash(headHash, 20) : '—';
  headEl.title = headHash;

  if (!anchorConfigured) {
    anchorEl.replaceChildren(
      el('span', {
        className: 'badge-neutral',
        text: state.lang === 'zh' ? '未配置独立锚点' : 'Not configured',
      }),
    );
    statsEl.textContent = '0 / 0';
  } else {
    const keyPart = anchor.key_id ? ` · ${anchor.key_id}` : '';
    anchorEl.replaceChildren(
      el('span', {
        className: `status-pill ${anchor.all_valid ? 'status-ok' : 'status-danger'}`,
        text: anchor.all_valid
          ? state.lang === 'zh'
            ? `全部有效${keyPart}`
            : `All valid${keyPart}`
          : state.lang === 'zh'
            ? `校验失败${keyPart}`
            : `Verification failed${keyPart}`,
      }),
    );
    statsEl.textContent =
      state.lang === 'zh'
        ? `${anchor.scope_count ?? 0} 个作用域 · ${anchor.total_records ?? 0} 条记录`
        : `${anchor.scope_count ?? 0} scope(s) · ${anchor.total_records ?? 0} record(s)`;
  }

  const verParts = [];
  if (report.verified_at) verParts.push(formatTimestamp(report.verified_at));
  if (report.server_version) verParts.push(`v${String(report.server_version).replace(/^v/, '')}`);
  verifiedAtEl.textContent = verParts.length ? verParts.join(' · ') : '—';

  const scopes = Array.isArray(anchor.scopes) ? anchor.scopes : [];
  if (scopes.length > 0) {
    scopesWrap.hidden = false;
    scopesWrap.replaceChildren(
      ...scopes.map((sc) => {
        const scValid = sc.valid !== false && !sc.rollback_detected;
        const scName = sc.scope || sc.id || 'default';
        const scMeta = `g${sc.generation ?? 0}#${sc.sequence ?? 0}${sc.head_hash ? ` · ${shortHash(sc.head_hash, 12)}` : ''}`;
        return el(
          'div',
          { className: 'admin-audit-scope-item' },
          el('span', { className: 'mono', text: scName }),
          el(
            'span',
            {
              className: `status-pill ${scValid ? 'status-ok' : 'status-danger'} mono`,
              title: sc.error || sc.head_hash || '',
              text: scValid
                ? scMeta
                : `${scMeta}${sc.error ? ` · ${sc.error}` : ''}`,
            },
          ),
        );
      }),
    );
  } else {
    scopesWrap.replaceChildren();
    scopesWrap.hidden = true;
  }
}

async function verifyAdminAuditChain() {
  const btn = byId('admin-audit-verify-btn');
  if (btn) btn.disabled = true;
  try {
    const data = await apiRequest('/api/admin/audit/verify');
    state.adminAuditReport = data;
    const { allOk, cordonValid, cordonMsg } = formatAdminAuditSummary(data);
    state.auditVerified = cordonValid;
    renderAdminAuditSection();
    renderHeaderAndRail();
    setBanner('admin-audit-verify-banner', cordonMsg, allOk ? 'ok' : 'danger');
    setBanner('audit-verify-banner', cordonMsg, allOk ? 'ok' : 'danger');
    showToast(cordonMsg, allOk ? 'ok' : 'danger');
  } catch (err) {
    setBanner('admin-audit-verify-banner', `✕ ${err.message}`, 'danger');
    showToast(`Audit verification failed: ${err.message}`, 'danger');
  } finally {
    if (btn) btn.disabled = false;
  }
}

async function verifyAuditChain() {
  if (isAdminOrOwner()) {
    try {
      const data = await apiRequest('/api/admin/audit/verify');
      state.adminAuditReport = data;
      const { allOk, cordonValid, cordonMsg } = formatAdminAuditSummary(data);
      state.auditVerified = cordonValid;
      renderAdminAuditSection();
      renderHeaderAndRail();
      setBanner('audit-verify-banner', cordonMsg, allOk ? 'ok' : 'danger');
      setBanner('admin-audit-verify-banner', cordonMsg, allOk ? 'ok' : 'danger');
      showToast(cordonMsg, allOk ? 'ok' : 'danger');
      return;
    } catch (err) {
      if (err.status !== 403 && err.status !== 404) {
        showToast(`Audit verification failed: ${err.message}`, 'danger');
        return;
      }
    }
  }
  try {
    const data = await apiRequest('/api/audit/verify');
    const valid =
      typeof data === 'boolean' ? data : Boolean(data && (data.valid ?? data.verified ?? data.ok));
    state.auditVerified = valid;
    const count = (data && (data.entries ?? data.count)) ?? state.auditEntries.length;
    setBanner(
      'audit-verify-banner',
      valid
        ? state.lang === 'zh'
          ? `✓ SHA-256 哈希链完整性校验通过（共 ${count} 条审计记录）。`
          : `✓ SHA-256 hash chain cryptographically verified across ${count} record(s) from genesis anchor.`
        : state.lang === 'zh'
          ? '✕ SHA-256 哈希链校验失败 — 检测到潜在篡改！'
          : '✕ SHA-256 hash chain verification FAILED — possible tampering detected!',
      valid ? 'ok' : 'danger',
    );
    renderHeaderAndRail();
    showToast(
      valid ? `SHA-256 audit chain verified (${count} entries).` : 'Audit chain integrity failure!',
      valid ? 'ok' : 'danger',
    );
  } catch (err) {
    showToast(`Audit verification failed: ${err.message}`, 'danger');
  }
}

function renderSopPanelSelector() {
  const select = byId('sop-target-panel');
  if (!select) return;
  const current = select.value || state.selectedPanelId;
  select.replaceChildren(
    ...state.panels.map((p) =>
      el('option', {
        value: p.panel_id,
        selected: p.panel_id === current,
        text: `${p.room_name || p.panel_id} (${p.panel_id})`,
      }),
    ),
  );
}

function renderSopsView() {
  renderSopPanelSelector();

  const catalogEl = byId('sop-catalog-list');
  if (state.sops.length === 0) {
    catalogEl.replaceChildren(el('p', { className: 'muted-text', text: 'No SOP definitions registered.' }));
  } else {
    catalogEl.replaceChildren(
      ...state.sops.map((sop) => {
        const sopId = sop.id || sop.sop_id || '';
        const stepCount = Array.isArray(sop.steps) ? sop.steps.length : sop.step_count;
        return el(
          'div',
          { className: 'sop-item-card' },
          el(
            'div',
            { className: 'sop-item-top' },
            el(
              'div',
              null,
              el('strong', { text: sop.title || sop.name || sopId }),
              el('div', {
                className: 'muted-text mono',
                text: `${sopId}${sop.version ? ` · v${sop.version}` : ''}${stepCount ? ` · ${stepCount} steps` : ''}`,
              }),
            ),
            el('button', {
              type: 'button',
              className: 'btn btn-primary btn-xs',
              text: t('sops.runBtn'),
              onClick: () => runSopOnSelectedPanel(sopId),
            }),
          ),
          sop.description ? el('p', { className: 'muted-text', text: sop.description }) : null,
        );
      }),
    );
  }

  byId('sop-pending-badge').textContent = `${state.sopPending.length}`;
  const pendingEl = byId('sop-pending-list');
  if (state.sopPending.length === 0) {
    pendingEl.replaceChildren(
      el('p', {
        className: 'muted-text',
        text:
          state.lang === 'zh'
            ? '当前没有挂起在 human_gate 的 SOP 实例。'
            : 'No SOP runs currently suspended at a human_gate checkpoint.',
      }),
    );
  } else {
    pendingEl.replaceChildren(
      ...state.sopPending.map((cp) => {
        const runId = cp.run_id || cp.id;
        const noteInput = el('input', {
          type: 'text',
          value: 'Verified room schedule and signed manifest checks.',
          'aria-label': `Decision note for SOP run ${runId}`,
        });
        return el(
          'div',
          { className: 'sop-gate-card' },
          el(
            'div',
            { className: 'sop-item-top' },
            el('strong', { className: 'mono', text: `${cp.sop_id} · gate: ${cp.suspended_step_id || 'human_gate'}` }),
            el('span', { className: 'risk-pill risk-l2', text: 'Suspended' }),
          ),
          el('div', {
            className: 'muted-text mono',
            text: `Run ${runId} · spec ${shortHash(cp.spec_digest, 12)}`,
          }),
          cp.prompt ? el('p', { text: cp.prompt }) : null,
          noteInput,
          el(
            'div',
            { className: 'btn-group' },
            el('button', {
              type: 'button',
              className: 'btn btn-primary btn-xs',
              text: t('sops.approveResume'),
              onClick: () => resumeSopRun(runId, true, noteInput.value.trim()),
            }),
            el('button', {
              type: 'button',
              className: 'btn btn-danger-outline btn-xs',
              text: t('sops.rejectEscalate'),
              onClick: () => resumeSopRun(runId, false, noteInput.value.trim() || 'Rejected by operator'),
            }),
          ),
        );
      }),
    );
  }

  renderLatestSopTrace();
}

function renderLatestSopTrace() {
  const section = byId('sop-trace-section');
  const trace = state.latestSopTrace;
  if (!trace) {
    section.hidden = true;
    return;
  }
  section.hidden = false;
  byId('sop-trace-meta').textContent = `Run ${trace.run_id || '—'} · ${trace.sop_id || ''} v${trace.sop_version || ''}`;

  const statePill = byId('sop-trace-state');
  const runState = trace.state;
  if (runState === 'completed') {
    statePill.className = 'status-pill status-ok';
    statePill.textContent = '✓ Completed';
  } else if (runState && typeof runState === 'object' && runState.suspended) {
    statePill.className = 'status-pill status-warn';
    statePill.textContent = `⏸ Suspended at ${runState.suspended.step_id}`;
  } else if (runState && typeof runState === 'object' && runState.escalated) {
    statePill.className = 'status-pill status-danger';
    statePill.textContent = `✕ Escalated at ${runState.escalated.step_id}`;
  } else {
    statePill.className = 'status-pill status-neutral';
    statePill.textContent = String(runState || 'Unknown');
  }

  const steps = Array.isArray(trace.steps) ? trace.steps : [];
  byId('sop-trace-steps').replaceChildren(
    ...steps.map((step, index) => {
      const outcomeStr = typeof step.outcome === 'string' ? step.outcome : JSON.stringify(step.outcome);
      const tone =
        outcomeStr === 'succeeded' || outcomeStr.includes('approved_by_human')
          ? 'status-ok'
          : outcomeStr.includes('failed') || outcomeStr.includes('rejected')
            ? 'status-danger'
            : 'status-warn';
      return el(
        'li',
        { className: 'trace-step' },
        el(
          'div',
          { className: 'trace-step-top' },
          el('strong', {
            className: 'mono',
            text: `${index + 1}. ${step.step_id} (${step.kind}${step.tool ? ` · ${step.tool}` : ''})`,
          }),
          el('span', { className: `status-pill ${tone}`, text: outcomeStr }),
        ),
        step.audit_seq !== undefined && step.audit_seq !== null
          ? el('div', {
              className: 'muted-text mono',
              text: `Cordon Audit #${step.audit_seq} · ${shortHash(step.audit_hash, 14)}`,
            })
          : null,
        step.intervention_note ? el('p', { className: 'muted-text', text: `Note: ${step.intervention_note}` }) : null,
        step.output && Object.keys(step.output).length > 0
          ? el('pre', { className: 'code-block', text: JSON.stringify(step.output, null, 2) })
          : null,
      );
    }),
  );
}

async function runSopOnSelectedPanel(sopId) {
  if (String(sopId || '').startsWith('infra-')) {
    const targetDomain =
      (state.infraDomains[0] && state.infraDomains[0].domain) || 'example.com';
    await triggerInfraSop(sopId, targetDomain);
    return;
  }
  const select = byId('sop-target-panel');
  const panelId = (select && select.value) || state.selectedPanelId;
  if (!panelId) {
    showToast('Select a target conference panel first.', 'warn');
    return;
  }
  try {
    const res = await apiRequest(`/api/panels/${encodeURIComponent(panelId)}/sop/run`, {
      method: 'POST',
      body: { sop_id: sopId },
    });
    state.latestSopTrace = res.trace || res;
    renderLatestSopTrace();
    await Promise.all([loadSops(), loadAudit(), loadSummary()]);
    showToast(`Started SOP '${sopId}' on ${panelId}.`, 'ok');
  } catch (err) {
    showToast(`Failed to run SOP '${sopId}': ${err.message}`, 'danger');
  }
}

async function resumeSopRun(runId, approved, note) {
  try {
    const res = await apiRequest(`/api/sop/runs/${encodeURIComponent(runId)}/resume`, {
      method: 'POST',
      body: { approved, note: note || null },
    });
    state.latestSopTrace = res.trace || res;
    renderLatestSopTrace();
    await Promise.all([
      loadSops(),
      loadAudit(),
      loadSummary(),
      isOperatorOrAdmin() ? loadInfraData() : Promise.resolve(),
    ]);
    showToast(
      approved ? `Approved & resumed SOP run ${runId}.` : `Rejected & escalated SOP run ${runId}.`,
      approved ? 'ok' : 'warn',
    );
  } catch (err) {
    showToast(`Failed to resume SOP run: ${err.message}`, 'danger');
  }
}

function renderAuditTable() {
  const tbody = byId('audit-table-body');
  const entries = [...state.auditEntries].sort((a, b) => (b.seq ?? 0) - (a.seq ?? 0));

  if (entries.length === 0) {
    tbody.replaceChildren(
      el(
        'tr',
        null,
        el('th', { scope: 'row', text: '—' }),
        el('td', { colspan: '7', className: 'muted-text', text: 'No audit entries recorded yet.' }),
      ),
    );
    return;
  }

  tbody.replaceChildren(
    ...entries.map((entry) => {
      const outcome = describeAuditOutcome(entry.outcome);
      return el(
        'tr',
        null,
        el('th', { scope: 'row', text: `#${entry.seq}` }),
        el('td', { className: 'tabular', text: formatTimestamp(entry.timestamp) }),
        el('td', { className: 'mono', text: entry.actor || entry.principal_id || '—' }),
        el('td', { className: 'mono', text: entry.action || '—' }),
        el('td', null, renderRiskPill(entry.risk_tier)),
        el(
          'td',
          null,
          el('span', {
            className: `status-pill ${outcome.tone}`,
            title: outcome.detail || outcome.label,
            text: outcome.detail ? `${outcome.label}: ${outcome.detail}` : outcome.label,
          }),
        ),
        el('td', {
          className: 'hash-cell',
          title: entry.params_digest || '',
          text: shortHash(entry.params_digest, 12),
        }),
        el('td', {
          className: 'hash-cell',
          title: entry.entry_hash || '',
          text: shortHash(entry.entry_hash, 14),
        }),
      );
    }),
  );
}

function exportAuditJsonlLocal() {
  const lines = state.auditEntries.map((entry) => JSON.stringify(entry)).join('\n');
  const blob = new Blob([lines ? `${lines}\n` : ''], { type: 'application/x-ndjson' });
  const url = URL.createObjectURL(blob);
  const link = el('a', { href: url, download: 'workdeck-audit.ndjson' });
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

async function exportAdminAuditNdjson({ fallbackLocal = false } = {}) {
  try {
    const resp = await fetch(`${window.location.origin}/api/admin/audit/export`, {
      method: 'GET',
      credentials: 'same-origin',
      headers: { Accept: 'application/x-ndjson, text/plain' },
    });
    if (!resp.ok) {
      if (fallbackLocal && (resp.status === 403 || resp.status === 404)) {
        exportAuditJsonlLocal();
        return;
      }
      throw new Error(`HTTP ${resp.status} ${resp.statusText}`);
    }
    const blob = await resp.blob();
    const url = URL.createObjectURL(blob);
    const link = el('a', { href: url, download: 'workdeck-audit.ndjson' });
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
    showToast(
      state.lang === 'zh' ? '已导出 workdeck-audit.ndjson' : 'Exported workdeck-audit.ndjson.',
      'ok',
    );
  } catch (err) {
    if (fallbackLocal) {
      exportAuditJsonlLocal();
      return;
    }
    setBanner('admin-audit-verify-banner', `✕ ${err.message}`, 'danger');
    showToast(`Audit export failed: ${err.message}`, 'danger');
  }
}

function exportAuditJsonl() {
  if (isAdminOrOwner()) {
    exportAdminAuditNdjson({ fallbackLocal: true });
    return;
  }
  exportAuditJsonlLocal();
}

function initCopilotAndSopsHandlers() {
  byId('copilot-input').addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
      e.preventDefault();
      byId('copilot-form').requestSubmit();
    }
  });

  byId('copilot-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const input = byId('copilot-input');
    const prompt = input.value.trim();
    if (!prompt) return;
    input.value = '';
    await sendCopilotPrompt(prompt);
  });

  for (const chip of document.querySelectorAll('[data-copilot-prompt]')) {
    chip.addEventListener('click', () => {
      const prompt =
        (state.lang === 'zh' ? chip.dataset.copilotPromptZh : chip.dataset.copilotPromptEn) ||
        chip.dataset.copilotPrompt;
      if (prompt) sendCopilotPrompt(prompt);
    });
  }

  byId('mcp-probe-btn').addEventListener('click', probeMcpTools);
  byId('mcp-copy-btn').addEventListener('click', () => {
    copyText(`${window.location.origin}/api/mcp`, '/api/mcp');
  });

  byId('sops-refresh-btn').addEventListener('click', () => {
    Promise.all([loadSops(), loadAudit()]);
  });
  byId('audit-verify-btn').addEventListener('click', verifyAuditChain);
  byId('audit-export-btn').addEventListener('click', exportAuditJsonl);
}

// ============================================================================
// VIEW 8: DIRECTORY & ADMIN (Departments, Members, Invites, Verified Backup)
// ============================================================================

async function loadDirectory() {
  try {
    const [deptData, memData] = await Promise.all([
      apiRequest('/api/org/departments'),
      apiRequest('/api/org/members'),
    ]);
    state.departments = extractList(deptData, ['departments', 'items']);
    state.members = extractList(memData, ['members', 'users', 'items']);

    if (isAdminOrOwner()) {
      try {
        const invData = await apiRequest('/api/org/invites');
        state.invites = extractList(invData, ['invites', 'items']);
      } catch {
        state.invites = [];
      }
      await loadEnterpriseAdminData();
    } else {
      state.invites = [];
      state.adminLlm = null;
      state.incomingWebhooks = [];
      state.outgoingWebhooks = [];
      state.webhookDeliveries = [];
      state.adminSso = null;
      state.adminStorage = null;
      state.adminAuditReport = null;
    }

    renderDirectoryView();
    renderMessengerView();
    renderTasksView();
    renderApprovalsView();
    renderCalendarView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load organization directory: ${err.message}`, 'danger');
  }
}

async function loadEnterpriseAdminData() {
  if (!isAdminOrOwner()) return;
  const [llmRes, whInRes, whOutRes, ssoRes, storageRes] = await Promise.allSettled([
    apiRequest('/api/admin/llm'),
    apiRequest('/api/webhooks/incoming'),
    apiRequest('/api/webhooks/outgoing'),
    apiRequest('/api/admin/sso'),
    apiRequest('/api/admin/storage'),
  ]);

  if (llmRes.status === 'fulfilled') state.adminLlm = llmRes.value;
  if (whInRes.status === 'fulfilled') {
    state.incomingWebhooks = extractList(whInRes.value, ['webhooks', 'items']);
  }
  if (whOutRes.status === 'fulfilled') {
    state.outgoingWebhooks = extractList(whOutRes.value, ['webhooks', 'items']);
    state.webhookDeliveries = extractList(whOutRes.value, ['deliveries', 'items']);
  }
  if (ssoRes.status === 'fulfilled') state.adminSso = ssoRes.value;
  if (storageRes.status === 'fulfilled') state.adminStorage = storageRes.value;
  renderEnterpriseAdminSection(true);
}

function renderWebhookChannelSelect() {
  const sel = byId('wh-in-channel');
  if (!sel) return;
  const prev = sel.value;
  const eligible = state.channels.filter((c) => c.kind !== 'direct');
  if (eligible.length === 0) {
    sel.replaceChildren(el('option', { value: 'general', text: '# general' }));
    return;
  }
  sel.replaceChildren(
    ...eligible.map((ch) =>
      el('option', {
        value: ch.id,
        selected: ch.id === prev,
        text: getChannelDisplayLabel(ch),
      }),
    ),
  );
}

function populateLlmFormFromState() {
  const cfg = state.adminLlm;
  if (!cfg) return;
  byId('llm-enabled').checked = Boolean(cfg.enabled);
  byId('llm-provider-name').value = cfg.provider_name || 'OpenAI-Compatible';
  byId('llm-base-url').value = cfg.base_url || 'https://api.example.com/v1';
  byId('llm-model').value = cfg.model || 'gpt-4o-mini';
  byId('llm-temperature').value = String(cfg.temperature ?? 0.2);
  byId('llm-max-tokens').value = String(cfg.max_tokens ?? 1024);
  byId('llm-api-key').value = '';
  byId('llm-clear-api-key').checked = false;
}

function populateSsoFormFromState() {
  const cfg = state.adminSso;
  if (!cfg) return;
  byId('sso-enabled').checked = Boolean(cfg.enabled);
  byId('sso-display-name').value = cfg.display_name || 'Enterprise SSO';
  byId('sso-issuer-url').value = cfg.issuer_url || '';
  byId('sso-auth-endpoint').value = cfg.authorization_endpoint || '';
  byId('sso-token-endpoint').value = cfg.token_endpoint || '';
  byId('sso-userinfo-endpoint').value = cfg.userinfo_endpoint || '';
  byId('sso-client-id').value = cfg.client_id || '';
  byId('sso-client-secret').value = '';
  byId('sso-clear-secret').checked = false;
  byId('sso-default-role').value = cfg.default_role || 'member';
  byId('sso-admin-groups').value = Array.isArray(cfg.admin_groups) ? cfg.admin_groups.join(', ') : '';
  byId('sso-auto-provision').checked = Boolean(cfg.auto_provision);
}

function renderEnterpriseAdminSection(syncFormInputs = false) {
  const section = byId('admin-enterprise-section');
  if (!section) return;
  const admin = isAdminOrOwner();
  section.hidden = !admin;
  if (!admin) {
    byId('wh-in-created-box').hidden = true;
    byId('wh-in-created-url').textContent = '';
    byId('wh-in-created-secret').textContent = '';
    byId('wh-in-curl-snippet').textContent = '';
    byId('wh-out-created-box').hidden = true;
    byId('wh-out-created-secret').textContent = '';
    state.lastCreatedIncomingWebhook = null;
    state.lastCreatedOutgoingWebhook = null;
    return;
  }

  // Card A: LLM
  if (state.adminLlm) {
    if (syncFormInputs) populateLlmFormFromState();
    const hasKey = Boolean(state.adminLlm.has_api_key);
    const keyBadge = byId('llm-key-badge');
    keyBadge.className = hasKey ? 'status-pill status-ok' : 'badge-neutral';
    keyBadge.textContent = hasKey ? t('llm.keyConfigured') : t('llm.keyNotSet');
    byId('llm-api-key').setAttribute(
      'placeholder',
      hasKey ? t('llm.apiKeyConfiguredPlaceholder') : t('llm.apiKeyPlaceholder'),
    );
    byId('llm-clear-key-wrap').hidden = !hasKey;
  }

  // Card B: Webhooks
  renderWebhookChannelSelect();

  const whInList = byId('wh-in-list');
  if (state.incomingWebhooks.length === 0) {
    whInList.replaceChildren(el('p', { className: 'muted-text', text: t('webhooks.emptyIn') }));
  } else {
    whInList.replaceChildren(
      ...state.incomingWebhooks.map((wh) =>
        el(
          'div',
          { className: 'webhook-item-card' },
          el(
            'div',
            { className: 'webhook-item-top' },
            el(
              'div',
              { className: 'title-row' },
              el('strong', { text: wh.name }),
              el('span', { className: 'badge-neutral mono', text: `#${String(wh.channel_id || '').replace(/^#+/, '')}` }),
              wh.has_signing_secret ? el('span', { className: 'status-pill status-ok', text: 'HMAC' }) : null,
              el('span', {
                className: 'badge-neutral tabular',
                text:
                  state.lang === 'zh'
                    ? `${wh.delivery_count ?? 0} 次投递`
                    : `${wh.delivery_count ?? 0} deliveries`,
              }),
            ),
            el('button', {
              type: 'button',
              className: 'btn btn-danger-outline btn-xs',
              text: t('webhooks.revokeBtn'),
              onClick: async () => {
                try {
                  await apiRequest(`/api/webhooks/incoming/${encodeURIComponent(wh.id)}`, {
                    method: 'DELETE',
                  });
                  await loadEnterpriseAdminData();
                  showToast(
                    state.lang === 'zh' ? `已吊销入站机器人 ${wh.name}` : `Revoked incoming bot '${wh.name}'.`,
                    'warn',
                  );
                } catch (err) {
                  showToast(`Revoke failed: ${err.message}`, 'danger');
                }
              },
            }),
          ),
          el('div', {
            className: 'muted-text mono',
            text: `${wh.id}${wh.last_triggered_at ? ` · last: ${formatTimestamp(wh.last_triggered_at)}` : ''}`,
          }),
        ),
      ),
    );
  }

  const whOutList = byId('wh-out-list');
  if (state.outgoingWebhooks.length === 0) {
    whOutList.replaceChildren(el('p', { className: 'muted-text', text: t('webhooks.emptyOut') }));
  } else {
    whOutList.replaceChildren(
      ...state.outgoingWebhooks.map((wh) => {
        const recentDeliveries = state.webhookDeliveries
          .filter((d) => d.webhook_id === wh.id)
          .slice(-5)
          .reverse();
        return el(
          'div',
          { className: 'webhook-item-card' },
          el(
            'div',
            { className: 'webhook-item-top' },
            el(
              'div',
              null,
              el('strong', { text: wh.name }),
              el('div', { className: 'muted-text mono', text: wh.url }),
            ),
            el(
              'div',
              { className: 'btn-group' },
              el('button', {
                type: 'button',
                className: 'btn btn-secondary btn-xs',
                text: t('webhooks.testPingBtn'),
                onClick: async () => {
                  try {
                    const res = await apiRequest(`/api/webhooks/outgoing/${encodeURIComponent(wh.id)}/test`, {
                      method: 'POST',
                    });
                    const del = res && res.delivery;
                    await loadEnterpriseAdminData();
                    if (del && del.ok) {
                      showToast(`Webhook ping OK (HTTP ${del.status_code ?? 200} · ${del.latency_ms} ms).`, 'ok');
                    } else {
                      showToast(
                        `Webhook ping failed: ${(del && (del.error || `HTTP ${del.status_code}`)) || 'unknown error'}`,
                        'warn',
                      );
                    }
                  } catch (err) {
                    showToast(`Test ping failed: ${err.message}`, 'danger');
                  }
                },
              }),
              el('button', {
                type: 'button',
                className: 'btn btn-danger-outline btn-xs',
                text: t('common.delete'),
                onClick: async () => {
                  try {
                    await apiRequest(`/api/webhooks/outgoing/${encodeURIComponent(wh.id)}`, {
                      method: 'DELETE',
                    });
                    await loadEnterpriseAdminData();
                    showToast(
                      state.lang === 'zh' ? `已删除出站订阅 ${wh.name}` : `Deleted outgoing webhook '${wh.name}'.`,
                      'warn',
                    );
                  } catch (err) {
                    showToast(`Delete failed: ${err.message}`, 'danger');
                  }
                },
              }),
            ),
          ),
          el(
            'div',
            { className: 'webhook-delivery-row' },
            ...(Array.isArray(wh.events) ? wh.events : []).map((evt) =>
              el('span', { className: 'badge-neutral mono', text: evt }),
            ),
          ),
          recentDeliveries.length > 0
            ? el(
                'div',
                { className: 'webhook-delivery-row' },
                ...recentDeliveries.map((del) =>
                  el('span', {
                    className: `status-pill ${del.ok ? 'status-ok' : 'status-danger'} mono tabular`,
                    title: del.error || `${del.event_type} · ${formatTimestamp(del.delivered_at)}`,
                    text: del.ok
                      ? `✓ ${del.event_type} · ${del.status_code ?? 200} (${del.latency_ms}ms)`
                      : `✕ ${del.event_type} · ${del.status_code ? `HTTP ${del.status_code}` : 'ERR'} (${del.latency_ms}ms)`,
                  }),
                ),
              )
            : null,
        );
      }),
    );
  }

  // Card C: OIDC SSO
  if (state.adminSso) {
    if (syncFormInputs) populateSsoFormFromState();
    const hasSecret = Boolean(state.adminSso.has_client_secret);
    const secBadge = byId('sso-secret-badge');
    secBadge.className = hasSecret ? 'status-pill status-ok' : 'badge-neutral';
    secBadge.textContent = hasSecret ? t('sso.secretConfigured') : t('sso.secretNotSet');
    byId('sso-client-secret').setAttribute(
      'placeholder',
      hasSecret ? t('sso.clientSecretConfiguredPlaceholder') : t('sso.clientSecretPlaceholder'),
    );
    byId('sso-clear-secret-wrap').hidden = !hasSecret;
  }

  // Card D: Storage Maintenance
  if (state.adminStorage) {
    const st = state.adminStorage.stats || {};
    byId('storage-mode-val').textContent = state.adminStorage.persistent
      ? t('storage.modePersistent')
      : t('storage.modeInMemory');
    byId('storage-snapshot-bytes').textContent = formatBytes(st.snapshot_bytes || 0);
    byId('storage-journal-bytes').textContent = formatBytes(st.journal_bytes || 0);
    byId('storage-journal-entries').textContent = String(st.journal_entries ?? 0);
  }

  // Card E: Security Audit Verification & OpenAPI 3.1
  renderAdminAuditSection();
}

function renderDirectoryView() {
  const admin = isAdminOrOwner();
  byId('new-dept-form').hidden = !admin;
  byId('admin-backup-card').hidden = !admin;
  byId('admin-invites-card').hidden = !admin;
  renderEnterpriseAdminSection(false);

  // Department tree
  byId('dept-count-pill').textContent = String(state.departments.length);
  const deptUl = byId('dept-tree-list');
  const roots = state.departments.filter((d) => !d.parent_id);
  const childrenMap = new Map();
  for (const d of state.departments) {
    if (d.parent_id) {
      if (!childrenMap.has(d.parent_id)) childrenMap.set(d.parent_id, []);
      childrenMap.get(d.parent_id).push(d);
    }
  }

  const deptRows = [];
  const pushDept = (dept, isChild = false) => {
    const memberCount = state.members.filter((m) => m.department_id === dept.id).length;
    deptRows.push(
      el(
        'li',
        { className: `dept-item${isChild ? ' dept-child' : ''}` },
        el('span', { text: `${isChild ? '↳ ' : '🏢 '}${dept.name}` }),
        el('span', { className: 'badge-neutral tabular', text: String(memberCount) }),
      ),
    );
    for (const child of childrenMap.get(dept.id) || []) {
      pushDept(child, true);
    }
  };
  for (const r of roots) pushDept(r, false);
  deptUl.replaceChildren(
    ...(deptRows.length > 0 ? deptRows : [el('li', { className: 'muted-text', text: 'No departments.' })]),
  );

  // Department selects (new dept parent + invite dept)
  const parentSel = byId('new-dept-parent');
  const inviteDeptSel = byId('invite-dept-select');
  const deptOptions = [
    el('option', { value: '', text: t('directory.topLevel') }),
    ...state.departments.map((d) => el('option', { value: d.id, text: d.name })),
  ];
  parentSel.replaceChildren(...deptOptions.map((o) => o.cloneNode(true)));
  inviteDeptSel.replaceChildren(
    el('option', { value: '', text: '—' }),
    ...state.departments.map((d) => el('option', { value: d.id, text: d.name })),
  );

  // Members list
  byId('members-count-pill').textContent = String(state.members.length);
  const onlineIds = new Set(state.onlineUsers.map((u) => u.user_id));
  const me = currentUser();
  const deptNameById = new Map(state.departments.map((d) => [d.id, d.name]));

  byId('members-list').replaceChildren(
    ...state.members.map((m) => {
      const isOnline = onlineIds.has(m.id);
      const isSelf = Boolean(me && me.id === m.id);
      const roleSelect = el(
        'select',
        {
          'aria-label': `Role for ${m.display_name}`,
          disabled: !admin || isSelf,
        },
        ...['owner', 'admin', 'operator', 'member', 'guest'].map((role) =>
          el('option', { value: role, selected: m.role === role, text: role }),
        ),
      );
      roleSelect.addEventListener('change', async () => {
        try {
          await apiRequest(`/api/org/members/${encodeURIComponent(m.id)}/role`, {
            method: 'PATCH',
            body: { role: roleSelect.value },
          });
          await loadDirectory();
          showToast(`Updated ${m.display_name} role to ${roleSelect.value}.`, 'ok');
        } catch (err) {
          showToast(`Role update failed: ${err.message}`, 'danger');
          await loadDirectory();
        }
      });

      return el(
        'article',
        { className: 'member-card' },
        el(
          'div',
          { className: 'member-info' },
          el('span', { className: 'avatar-circle', text: userInitials(m.display_name) }),
          el(
            'div',
            null,
            el(
              'div',
              { className: 'title-row' },
              el('strong', { text: m.display_name }),
              isOnline ? el('span', { className: 'status-pill status-ok', text: 'Online' }) : null,
              !m.active ? el('span', { className: 'status-pill status-danger', text: 'Disabled' }) : null,
            ),
            el('div', {
              className: 'muted-text mono',
              text: `${m.email} · ${m.title || 'Member'}${m.department_id && deptNameById.has(m.department_id) ? ` · ${deptNameById.get(m.department_id)}` : ''}`,
            }),
          ),
        ),
        el(
          'div',
          { className: 'member-controls' },
          admin
            ? roleSelect
            : el('span', { className: 'badge-neutral mono', text: m.role }),
          !isSelf && m.active
            ? el('button', {
                type: 'button',
                className: 'btn btn-secondary btn-xs',
                text: `💬 ${t('directory.dmBtn')}`,
                onClick: () => openDmWithUser(m.id),
              })
            : null,
          admin && !isSelf
            ? el('button', {
                type: 'button',
                className: `btn btn-xs ${m.active ? 'btn-danger-outline' : 'btn-emerald'}`,
                text: m.active ? t('directory.deactivate') : t('directory.activate'),
                onClick: async () => {
                  try {
                    await apiRequest(`/api/org/members/${encodeURIComponent(m.id)}/active`, {
                      method: 'PATCH',
                      body: { active: !m.active },
                    });
                    await loadDirectory();
                    showToast(
                      `${m.display_name} ${!m.active ? 'activated' : 'deactivated'}.`,
                      'info',
                    );
                  } catch (err) {
                    showToast(`Status update failed: ${err.message}`, 'danger');
                  }
                },
              })
            : null,
        ),
      );
    }),
  );

  // Invite codes list
  const invitesEl = byId('invites-list');
  if (state.invites.length === 0) {
    invitesEl.replaceChildren(
      el('p', {
        className: 'muted-text',
        text: state.lang === 'zh' ? '暂无有效邀请码，可在上方生成。' : 'No invite codes generated yet.',
      }),
    );
  } else {
    invitesEl.replaceChildren(
      ...state.invites.map((inv) =>
        el(
          'div',
          { className: 'invite-row' },
          el(
            'div',
            null,
            el('strong', { className: 'mono', text: inv.code }),
            el('div', {
              className: 'muted-text tabular',
              text: `role: ${inv.role} · uses: ${inv.uses}/${inv.max_uses} · expires: ${formatTimestamp(inv.expires_at)}`,
            }),
          ),
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-xs',
            text: t('common.copy'),
            onClick: () => copyText(inv.code, inv.code),
          }),
        ),
      ),
    );
  }
}

async function downloadVerifiedBackup() {
  setBanner('backup-status-banner', state.lang === 'zh' ? '正在生成 SHA-256 校验快照...' : 'Exporting verified snapshot...', 'info');
  try {
    const bundle = await apiRequest('/api/admin/export');
    const jsonText = JSON.stringify(bundle, null, 2);
    const blob = new Blob([jsonText], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const ts = new Date().toISOString().replace(/[:.]/g, '-');
    const link = el('a', { href: url, download: `workdeck-verified-backup-${ts}.json` });
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);

    setBanner(
      'backup-status-banner',
      `✓ Backup downloaded · SHA-256: ${shortHash(bundle.sha256_hex, 24)}`,
      'ok',
    );
    showToast('Downloaded SHA-256 verified workspace backup.', 'ok');
  } catch (err) {
    setBanner('backup-status-banner', `✕ Export failed: ${err.message}`, 'danger');
    showToast(`Backup export failed: ${err.message}`, 'danger');
  }
}

function initDirectoryHandlers() {
  byId('directory-refresh-btn').addEventListener('click', loadDirectory);

  byId('new-dept-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const name = byId('new-dept-name').value.trim();
    const parentId = byId('new-dept-parent').value || null;
    if (!name) return;
    try {
      await apiRequest('/api/org/departments', {
        method: 'POST',
        body: { name, parent_id: parentId },
      });
      byId('new-dept-name').value = '';
      await loadDirectory();
      showToast(`Department '${name}' created.`, 'ok');
    } catch (err) {
      showToast(`Create department failed: ${err.message}`, 'danger');
    }
  });

  byId('create-invite-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    try {
      const res = await apiRequest('/api/org/invites', {
        method: 'POST',
        body: {
          role: byId('invite-role-select').value,
          department_id: byId('invite-dept-select').value || null,
          ttl_hours: Number.parseInt(byId('invite-ttl-input').value, 10) || 72,
          max_uses: Number.parseInt(byId('invite-uses-input').value, 10) || 5,
        },
      });
      await loadDirectory();
      if (res && res.invite && res.invite.code) {
        showToast(`Invite code created: ${res.invite.code}`, 'ok');
      }
    } catch (err) {
      showToast(`Create invite failed: ${err.message}`, 'danger');
    }
  });

  byId('download-backup-btn').addEventListener('click', downloadVerifiedBackup);

  initEnterpriseAdminHandlers();
}

function initEnterpriseAdminHandlers() {
  byId('enterprise-refresh-btn').addEventListener('click', async () => {
    await loadEnterpriseAdminData();
    showToast(state.lang === 'zh' ? '已同步企业运维配置' : 'Enterprise ops configuration refreshed.', 'info');
  });

  // Card A: LLM Copilot Config & Connectivity Test
  byId('admin-llm-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('llm-status-banner', '');
    const apiKeyRaw = byId('llm-api-key').value.trim();
    const clearApiKey = Boolean(byId('llm-clear-api-key').checked);
    const body = {
      enabled: Boolean(byId('llm-enabled').checked),
      provider_name: byId('llm-provider-name').value.trim(),
      base_url: byId('llm-base-url').value.trim(),
      model: byId('llm-model').value.trim(),
      temperature: Number.parseFloat(byId('llm-temperature').value),
      max_tokens: Number.parseInt(byId('llm-max-tokens').value, 10),
      clear_api_key: clearApiKey,
    };
    if (apiKeyRaw) {
      body.api_key = apiKeyRaw;
    }
    try {
      state.adminLlm = await apiRequest('/api/admin/llm', { method: 'PUT', body });
      renderEnterpriseAdminSection(true);
      await loadCopilotStatus();
      setBanner(
        'llm-status-banner',
        state.lang === 'zh' ? '✓ LLM 配置已保存并生效。' : '✓ LLM Copilot configuration saved.',
        'ok',
      );
      showToast(state.lang === 'zh' ? 'LLM 配置已保存' : 'LLM configuration saved.', 'ok');
    } catch (err) {
      setBanner('llm-status-banner', `✕ ${err.message}`, 'danger');
    }
  });

  byId('llm-test-btn').addEventListener('click', async () => {
    const btn = byId('llm-test-btn');
    btn.disabled = true;
    setBanner(
      'llm-status-banner',
      state.lang === 'zh' ? '正在测试 LLM 连通性...' : 'Testing LLM connectivity...',
      'info',
    );
    try {
      const res = await apiRequest('/api/admin/llm/test', { method: 'POST' });
      const ms = res && res.latency_ms !== undefined ? `${res.latency_ms} ms` : '—';
      if (res && res.ok) {
        const replySnippet = String(res.reply || 'OK').slice(0, 120);
        setBanner(
          'llm-status-banner',
          `✓ ${res.provider_name || 'LLM'} (${res.model || ''}) responded in ${ms}: "${replySnippet}"`,
          'ok',
        );
      } else {
        setBanner(
          'llm-status-banner',
          `✕ LLM test failed (${ms}): ${(res && res.error) || 'Connection error'}`,
          'danger',
        );
      }
    } catch (err) {
      setBanner('llm-status-banner', `✕ ${err.message}`, 'danger');
    } finally {
      btn.disabled = false;
    }
  });

  // Card B: Incoming & Outgoing Webhooks
  byId('webhook-in-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const name = byId('wh-in-name').value.trim();
    const channelId = byId('wh-in-channel').value;
    const withSigningSecret = Boolean(byId('wh-in-signing').checked);
    if (!name || !channelId) return;
    try {
      const res = await apiRequest('/api/webhooks/incoming', {
        method: 'POST',
        body: {
          name,
          channel_id: channelId,
          with_signing_secret: withSigningSecret,
        },
      });
      byId('wh-in-name').value = '';
      byId('wh-in-signing').checked = false;

      const fullUrl = `${window.location.origin}${res.invoke_url || ''}`;
      const payloadJson = '{"msg_type":"text","content":{"text":"Release v1.0.0 deployed cleanly"}}';
      const curlLines = res.raw_signing_secret
        ? [
            '# Feishu / DingTalk / Workdeck JSON (HMAC-SHA256 signed)',
            `BODY='${payloadJson}'`,
            `SIG=$(printf '%s' "$BODY" | openssl dgst -sha256 -hmac '${res.raw_signing_secret}' | awk '{print $2}')`,
            `curl -X POST '${fullUrl}' \\`,
            "  -H 'Content-Type: application/json' \\",
            '  -H "X-Workdeck-Signature-256: sha256=${SIG}" \\',
            '  -d "$BODY"',
          ]
        : [
            '# Feishu / DingTalk / Workdeck compatible JSON payload',
            `curl -X POST '${fullUrl}' \\`,
            "  -H 'Content-Type: application/json' \\",
            `  -d '${payloadJson}'`,
          ];
      const curlSnippet = curlLines.join('\n');

      state.lastCreatedIncomingWebhook = {
        url: fullUrl,
        secret: res.raw_signing_secret || '',
        curl: curlSnippet,
      };
      byId('wh-in-created-url').textContent = fullUrl;
      byId('wh-in-curl-snippet').textContent = curlSnippet;
      const secretWrap = byId('wh-in-created-secret-wrap');
      if (res.raw_signing_secret) {
        secretWrap.hidden = false;
        byId('wh-in-created-secret').textContent = res.raw_signing_secret;
      } else {
        secretWrap.hidden = true;
        byId('wh-in-created-secret').textContent = '';
      }
      byId('wh-in-created-box').hidden = false;

      await loadEnterpriseAdminData();
      showToast(
        state.lang === 'zh' ? `已创建入站机器人 ${name}` : `Incoming webhook bot '${name}' created.`,
        'ok',
      );
    } catch (err) {
      showToast(`Create incoming webhook failed: ${err.message}`, 'danger');
    }
  });

  byId('wh-in-copy-url-btn').addEventListener('click', () => {
    if (state.lastCreatedIncomingWebhook && state.lastCreatedIncomingWebhook.url) {
      copyText(state.lastCreatedIncomingWebhook.url, t('webhooks.oneTimeUrl'));
    }
  });
  byId('wh-in-copy-secret-btn').addEventListener('click', () => {
    if (state.lastCreatedIncomingWebhook && state.lastCreatedIncomingWebhook.secret) {
      copyText(state.lastCreatedIncomingWebhook.secret, t('webhooks.oneTimeSecret'));
    }
  });
  byId('wh-in-copy-curl-btn').addEventListener('click', () => {
    if (state.lastCreatedIncomingWebhook && state.lastCreatedIncomingWebhook.curl) {
      copyText(state.lastCreatedIncomingWebhook.curl, 'cURL');
    }
  });

  byId('webhook-out-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const name = byId('wh-out-name').value.trim();
    const url = byId('wh-out-url').value.trim();
    const events = byId('wh-out-events')
      .value.split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    if (!name || !url || events.length === 0) return;
    try {
      const res = await apiRequest('/api/webhooks/outgoing', {
        method: 'POST',
        body: { name, url, events },
      });
      byId('wh-out-name').value = '';
      byId('wh-out-url').value = '';
      state.lastCreatedOutgoingWebhook = { secret: (res && res.signing_secret) || '' };
      if (state.lastCreatedOutgoingWebhook.secret) {
        byId('wh-out-created-secret').textContent = state.lastCreatedOutgoingWebhook.secret;
        byId('wh-out-created-box').hidden = false;
      }
      await loadEnterpriseAdminData();
      showToast(
        state.lang === 'zh' ? `已创建出站 Webhook ${name}` : `Outgoing webhook '${name}' created.`,
        'ok',
      );
    } catch (err) {
      showToast(`Create outgoing webhook failed: ${err.message}`, 'danger');
    }
  });

  byId('wh-out-copy-secret-btn').addEventListener('click', () => {
    if (state.lastCreatedOutgoingWebhook && state.lastCreatedOutgoingWebhook.secret) {
      copyText(state.lastCreatedOutgoingWebhook.secret, t('webhooks.outSecretTitle'));
    }
  });

  // Card C: Enterprise OIDC SSO
  byId('admin-sso-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('sso-status-banner', '');
    const secretRaw = byId('sso-client-secret').value.trim();
    const clearSecret = Boolean(byId('sso-clear-secret').checked);
    const adminGroups = byId('sso-admin-groups')
      .value.split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    const body = {
      enabled: Boolean(byId('sso-enabled').checked),
      display_name: byId('sso-display-name').value.trim() || 'Enterprise SSO',
      issuer_url: byId('sso-issuer-url').value.trim(),
      authorization_endpoint: byId('sso-auth-endpoint').value.trim(),
      token_endpoint: byId('sso-token-endpoint').value.trim(),
      userinfo_endpoint: byId('sso-userinfo-endpoint').value.trim(),
      client_id: byId('sso-client-id').value.trim(),
      clear_client_secret: clearSecret,
      default_role: byId('sso-default-role').value,
      admin_groups: adminGroups,
      auto_provision: Boolean(byId('sso-auto-provision').checked),
    };
    if (secretRaw) {
      body.client_secret = secretRaw;
    }
    try {
      state.adminSso = await apiRequest('/api/admin/sso', { method: 'PUT', body });
      renderEnterpriseAdminSection(true);
      await loadAuthStatus();
      setBanner(
        'sso-status-banner',
        state.lang === 'zh' ? '✓ 企业 OIDC SSO 配置已保存。' : '✓ Enterprise OIDC SSO configuration saved.',
        'ok',
      );
      showToast(state.lang === 'zh' ? 'OIDC SSO 配置已保存' : 'OIDC SSO configuration saved.', 'ok');
    } catch (err) {
      setBanner('sso-status-banner', `✕ ${err.message}`, 'danger');
    }
  });

  // Card D: Storage Maintenance & Verified Backup Restore
  byId('storage-export-btn').addEventListener('click', downloadVerifiedBackup);

  // Card E: Security Audit Verification & NDJSON Export
  const adminVerifyBtn = byId('admin-audit-verify-btn');
  if (adminVerifyBtn) {
    adminVerifyBtn.addEventListener('click', verifyAdminAuditChain);
  }
  const adminExportBtn = byId('admin-audit-export-btn');
  if (adminExportBtn) {
    adminExportBtn.addEventListener('click', () => exportAdminAuditNdjson({ fallbackLocal: false }));
  }

  byId('storage-refresh-btn').addEventListener('click', async () => {
    try {
      state.adminStorage = await apiRequest('/api/admin/storage');
      renderEnterpriseAdminSection(false);
    } catch (err) {
      setBanner('storage-status-banner', `✕ ${err.message}`, 'danger');
    }
  });

  byId('storage-compact-btn').addEventListener('click', async () => {
    const btn = byId('storage-compact-btn');
    btn.disabled = true;
    setBanner('storage-status-banner', state.lang === 'zh' ? '正在压缩 WAL 日志...' : 'Compacting WAL journal...', 'info');
    try {
      const res = await apiRequest('/api/admin/compact', { method: 'POST' });
      state.adminStorage = { persistent: Boolean(res.persistent), stats: res.stats };
      renderEnterpriseAdminSection(false);
      const msg = res.compacted
        ? state.lang === 'zh'
          ? '✓ WAL 日志压缩完成，快照已落盘。'
          : '✓ WAL journal compacted into atomic snapshot.'
        : state.lang === 'zh'
          ? '当前为内存/演示模式，无需磁盘压缩。'
          : 'Running in in-memory/demo mode (no disk WAL to compact).';
      setBanner('storage-status-banner', msg, res.compacted ? 'ok' : 'info');
      showToast(msg, res.compacted ? 'ok' : 'info');
    } catch (err) {
      setBanner('storage-status-banner', `✕ ${err.message}`, 'danger');
    } finally {
      btn.disabled = false;
    }
  });

  const restoreDialog = byId('restore-confirm-dialog');
  byId('restore-backup-file').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    e.target.value = '';
    if (!file) return;
    setBanner('storage-status-banner', '');
    try {
      const text = await file.text();
      const parsed = JSON.parse(text);
      if (
        !parsed ||
        typeof parsed !== 'object' ||
        typeof parsed.exported_at !== 'string' ||
        typeof parsed.sha256_hex !== 'string' ||
        typeof parsed.snapshot_json !== 'string'
      ) {
        throw new Error(
          state.lang === 'zh'
            ? '无效的校验备份文件（缺少 exported_at / sha256_hex / snapshot_json）。'
            : 'Invalid verified backup JSON (missing exported_at, sha256_hex, or snapshot_json).',
        );
      }
      // Fast client-side syntax check before opening destructive confirm dialog
      JSON.parse(parsed.snapshot_json);
      state.pendingRestoreBundle = parsed;
      state.pendingRestoreFilename = file.name;
      byId('restore-confirm-filename').textContent = file.name;
      byId('restore-confirm-exported-at').textContent = formatTimestamp(parsed.exported_at);
      byId('restore-confirm-sha256').textContent = parsed.sha256_hex;
      byId('restore-confirm-size').textContent = formatBytes(parsed.snapshot_json.length);

      restoreDialog.returnValue = '';
      if (!restoreDialog.open) {
        restoreDialog.showModal();
      }
    } catch (err) {
      setBanner('storage-status-banner', `✕ ${err.message}`, 'danger');
      showToast(`Backup parse failed: ${err.message}`, 'danger');
    }
  });

  restoreDialog.addEventListener('close', async () => {
    const choice = restoreDialog.returnValue;
    restoreDialog.returnValue = '';
    const bundle = state.pendingRestoreBundle;
    state.pendingRestoreBundle = null;
    state.pendingRestoreFilename = '';
    flushDeferredToasts();

    if (choice !== 'restore' || !bundle) return;

    setBanner(
      'storage-status-banner',
      state.lang === 'zh' ? '正在校验 SHA-256 并恢复快照...' : 'Verifying SHA-256 and restoring workspace...',
      'info',
    );
    try {
      const res = await apiRequest('/api/admin/restore', {
        method: 'POST',
        body: bundle,
      });
      state.adminStorage = { persistent: Boolean(res.persistent), stats: res.stats };
      setBanner(
        'storage-status-banner',
        state.lang === 'zh' ? '✓ 工作区已成功从校验备份恢复。' : '✓ Workspace restored from SHA-256 verified backup.',
        'ok',
      );
      showToast(
        state.lang === 'zh' ? '工作区已从备份恢复，正在重载数据...' : 'Workspace restored from backup. Reloading...',
        'ok',
      );
      await onAuthenticatedRefresh();
    } catch (err) {
      setBanner('storage-status-banner', `✕ Restore failed: ${err.message}`, 'danger');
      showToast(`Restore failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 2: ENTERPRISE MAIL (Webmail, Drafts, Mail-to-Task & Channel Forward)
// ============================================================================

function parseEmailCsv(raw) {
  return String(raw || '')
    .split(/[,;\n]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function mailFolderLabel(folder) {
  const map = {
    inbox: 'mail.folderInbox',
    sent: 'mail.folderSent',
    drafts: 'mail.folderDrafts',
    starred: 'mail.folderStarred',
    archive: 'mail.folderArchive',
    trash: 'mail.folderTrash',
  };
  return t(map[folder] || 'mail.folderInbox');
}

function deliveryModeBadge(mode) {
  const m = String(mode || 'internal');
  if (m === 'smtp_outbound') return { label: 'smtp_outbound', cls: 'status-pill status-info mono' };
  if (m === 'system_outbox') return { label: 'system_outbox', cls: 'status-pill status-warn mono' };
  return { label: 'internal', cls: 'badge-neutral mono' };
}

async function loadMail({ searchAllForId = null } = {}) {
  if (!state.auth.authenticated) return;
  try {
    const params = new URLSearchParams();
    if (!searchAllForId) {
      if (state.mailFolder === 'starred') {
        params.set('starred', 'true');
      } else if (state.mailFolder) {
        params.set('folder', state.mailFolder);
      }
      if (state.mailQuery.trim()) {
        params.set('q', state.mailQuery.trim());
      }
    }
    const qs = params.toString();
    const mailUrl = qs ? `/api/mail?${qs}` : '/api/mail';
    const data = await apiRequest(mailUrl);
    const messages = extractList(data, ['messages', 'items']);
    state.mailMessages = messages;
    state.mailUnreadCount = Number(data && data.unread_count) || 0;

    if (searchAllForId) {
      const hit = messages.find((m) => m.id === searchAllForId);
      if (hit) {
        state.mailFolder = hit.folder || 'inbox';
        state.selectedMailId = hit.id;
      }
    } else if (state.selectedMailId && !messages.some((m) => m.id === state.selectedMailId)) {
      state.selectedMailId = messages.length > 0 ? messages[0].id : null;
    } else if (!state.selectedMailId && messages.length > 0) {
      state.selectedMailId = messages[0].id;
    }

    renderMailView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load mail: ${err.message}`, 'danger');
  }
}

function renderMailForwardChannelSelect() {
  const sel = byId('mail-forward-channel-select');
  if (!sel) return;
  const prev = sel.value;
  const channels = state.channels.filter((c) => c.kind !== 'direct');
  if (channels.length === 0) {
    sel.replaceChildren(el('option', { value: 'general', text: '#general' }));
    return;
  }
  sel.replaceChildren(
    ...channels.map((c) =>
      el('option', {
        value: c.id,
        selected: c.id === prev || (!prev && c.id === 'general'),
        text: getChannelDisplayLabel(c),
      }),
    ),
  );
}

function getSelectedMail() {
  return state.mailMessages.find((m) => m.id === state.selectedMailId) || null;
}

async function selectMailMessage(msg) {
  if (!msg) return;
  state.selectedMailId = msg.id;
  renderMailView();
  if (!msg.read && msg.folder !== 'sent' && msg.folder !== 'drafts') {
    try {
      const res = await apiRequest(`/api/mail/${encodeURIComponent(msg.id)}`, {
        method: 'PATCH',
        body: { read: true },
      });
      if (res && res.message) {
        Object.assign(msg, res.message);
      } else {
        msg.read = true;
      }
      state.mailUnreadCount = Math.max(0, state.mailUnreadCount - 1);
      renderMailView();
      renderHeaderAndRail();
    } catch {
      // Non-fatal
    }
  }
}

function renderMailView() {
  for (const btn of document.querySelectorAll('.mail-folder-btn')) {
    btn.setAttribute('aria-current', btn.dataset.mailFolder === state.mailFolder ? 'true' : 'false');
  }

  const folderUnreadPill = byId('mail-folder-unread-pill');
  if (folderUnreadPill) {
    folderUnreadPill.textContent = String(state.mailUnreadCount);
  }
  byId('mail-list-heading').textContent = mailFolderLabel(state.mailFolder);
  byId('mail-list-count').textContent = String(state.mailMessages.length);
  renderMailForwardChannelSelect();

  const listEl = byId('mail-message-list');
  if (state.mailMessages.length === 0) {
    listEl.replaceChildren(el('p', { className: 'muted-text', text: t('mail.emptyFolder') }));
  } else {
    listEl.replaceChildren(
      ...state.mailMessages.map((msg) => {
        const isSelected = msg.id === state.selectedMailId;
        const dm = deliveryModeBadge(msg.delivery_mode);
        const senderText =
          msg.folder === 'sent' || msg.folder === 'drafts'
            ? `To: ${(msg.to || []).join(', ') || '(draft)'}`
            : msg.from_name || msg.from_address;

        const starBtn = el('button', {
          type: 'button',
          className: `mail-star-btn${msg.starred ? ' is-starred' : ''}`,
          'aria-label': msg.starred ? t('mail.unstarBtn') : t('mail.starBtn'),
          text: msg.starred ? '★' : '☆',
          onClick: async (e) => {
            e.stopPropagation();
            try {
              const res = await apiRequest(`/api/mail/${encodeURIComponent(msg.id)}`, {
                method: 'PATCH',
                body: { starred: !msg.starred },
              });
              if (res && res.message) Object.assign(msg, res.message);
              else msg.starred = !msg.starred;
              if (state.mailFolder === 'starred' && !msg.starred) {
                await loadMail();
              } else {
                renderMailView();
              }
            } catch (err) {
              showToast(`Star update failed: ${err.message}`, 'danger');
            }
          },
        });

        const item = el(
          'div',
          {
            className: `mail-item${isSelected ? ' is-selected' : ''}${!msg.read ? ' is-unread' : ''}`,
            tabIndex: '0',
            onClick: () => selectMailMessage(msg),
            onKeydown: (e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                selectMailMessage(msg);
              }
            },
          },
          el(
            'div',
            { className: 'mail-item-top' },
            el(
              'div',
              { className: 'mail-item-sender-wrap' },
              !msg.read ? el('span', { className: 'mail-unread-dot', 'aria-hidden': 'true' }) : null,
              el('span', { className: 'mail-item-sender', text: senderText }),
            ),
            el(
              'div',
              { className: 'btn-group' },
              el('span', { className: 'muted-text tabular', text: formatTimestamp(msg.created_at) }),
              starBtn,
            ),
          ),
          el('div', { className: 'mail-item-subject', text: msg.subject || '(no subject)' }),
          el('div', { className: 'mail-item-preview', text: (msg.body || '').slice(0, 140) }),
          el(
            'div',
            { className: 'mail-item-footer' },
            el('span', { className: dm.cls, text: dm.label }),
            el(
              'div',
              { className: 'btn-group' },
              msg.ics_content ? el('span', { className: 'status-pill status-info', text: '📅 .ics' }) : null,
              Array.isArray(msg.attachments) && msg.attachments.length > 0
                ? el('span', { className: 'badge-neutral', text: `📎 ${msg.attachments.length}` })
                : null,
              msg.linked_task_id
                ? el('span', { className: 'status-pill status-ok mono', text: '✅ Task' })
                : null,
            ),
          ),
        );
        return item;
      }),
    );
  }

  // Reading Pane
  const active = getSelectedMail();
  const emptyEl = byId('mail-reader-empty');
  const contentEl = byId('mail-reader-content');
  if (!active) {
    emptyEl.hidden = false;
    contentEl.hidden = true;
    return;
  }

  emptyEl.hidden = true;
  contentEl.hidden = false;

  const dm = deliveryModeBadge(active.delivery_mode);
  byId('mail-reader-subject').textContent = active.subject || '(no subject)';
  const dmPill = byId('mail-reader-delivery-pill');
  dmPill.className = dm.cls;
  dmPill.textContent = dm.label;

  byId('mail-reader-ics-badge').hidden = !active.ics_content;
  const taskBadge = byId('mail-reader-task-badge');
  if (active.linked_task_id) {
    taskBadge.hidden = false;
    taskBadge.textContent = `Task: ${active.linked_task_id}`;
  } else {
    taskBadge.hidden = true;
  }

  byId('mail-reader-from').textContent = active.from_name
    ? `${active.from_name} <${active.from_address}>`
    : active.from_address;
  byId('mail-reader-to').textContent = (active.to || []).join(', ') || '—';

  const ccList = Array.isArray(active.cc) ? active.cc : [];
  byId('mail-reader-cc-row').hidden = ccList.length === 0;
  byId('mail-reader-cc').textContent = ccList.join(', ');

  byId('mail-reader-date').textContent = formatTimestamp(active.created_at);
  byId('mail-reader-status').textContent = active.delivery_status || active.delivery_mode || 'delivered';
  byId('mail-reader-body').textContent = active.body || '';

  byId('mail-action-edit-draft-btn').hidden = active.folder !== 'drafts';
  byId('mail-action-star-btn').textContent = active.starred ? `★ ${t('mail.unstarBtn')}` : `☆ ${t('mail.starBtn')}`;
  byId('mail-action-read-btn').textContent = active.read ? t('mail.markUnreadBtn') : t('mail.markReadBtn');

  const icsBox = byId('mail-reader-ics-box');
  if (active.ics_content) {
    icsBox.hidden = false;
    byId('mail-reader-ics-preview').textContent = active.ics_content;
  } else {
    icsBox.hidden = true;
    byId('mail-reader-ics-preview').textContent = '';
  }

  const attWrap = byId('mail-reader-attachments-wrap');
  const attList = byId('mail-reader-attachments');
  const attachments = Array.isArray(active.attachments) ? active.attachments : [];
  if (attachments.length > 0) {
    attWrap.hidden = false;
    attList.replaceChildren(
      ...attachments.map((att) =>
        el('a', {
          className: 'attachment-chip',
          href: `/api/files/${encodeURIComponent(att.blob_id)}`,
          target: '_blank',
          rel: 'noopener noreferrer',
          text: `📎 ${att.filename} (${formatBytes(att.size_bytes)})`,
        }),
      ),
    );
  } else {
    attWrap.hidden = true;
    attList.replaceChildren();
  }
}

function renderMailComposeAttachments() {
  const tray = byId('mail-compose-attachments');
  if (state.mailComposeAttachments.length === 0) {
    tray.hidden = true;
    tray.replaceChildren();
    return;
  }
  tray.hidden = false;
  tray.replaceChildren(
    ...state.mailComposeAttachments.map((att, idx) =>
      el(
        'span',
        { className: 'attachment-chip' },
        el('span', { text: `📎 ${att.filename} (${formatBytes(att.size_bytes)})` }),
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-xs',
          text: '×',
          'aria-label': `Remove ${att.filename}`,
          onClick: () => {
            state.mailComposeAttachments.splice(idx, 1);
            renderMailComposeAttachments();
          },
        }),
      ),
    ),
  );
}

function openMailComposeDialog(prefill = {}) {
  const dialog = byId('mail-compose-dialog');
  if (!dialog) return;
  byId('mail-compose-to').value = prefill.to || '';
  byId('mail-compose-cc').value = prefill.cc || '';
  byId('mail-compose-bcc').value = prefill.bcc || '';
  byId('mail-compose-subject').value = prefill.subject || '';
  byId('mail-compose-body').value = prefill.body || '';
  state.mailComposeThreadId = prefill.threadId || null;
  state.mailComposeDraftId = prefill.draftId || null;
  state.mailComposeAttachments = Array.isArray(prefill.attachments) ? [...prefill.attachments] : [];
  byId('mail-compose-upload-status').textContent = '';
  setBanner('mail-compose-banner', '');
  renderMailComposeAttachments();
  dialog.returnValue = '';
  if (!dialog.open) {
    dialog.showModal();
  }
}

function collectMailComposePayload() {
  return {
    to: parseEmailCsv(byId('mail-compose-to').value),
    cc: parseEmailCsv(byId('mail-compose-cc').value),
    bcc: parseEmailCsv(byId('mail-compose-bcc').value),
    subject: byId('mail-compose-subject').value.trim(),
    body: byId('mail-compose-body').value,
    attachments: state.mailComposeAttachments,
    thread_id: state.mailComposeThreadId || undefined,
    draft_id: state.mailComposeDraftId || undefined,
  };
}

function initMailHandlers() {
  byId('mail-refresh-btn').addEventListener('click', () => loadMail());

  byId('mail-compose-btn').addEventListener('click', () => openMailComposeDialog());

  for (const btn of document.querySelectorAll('.mail-folder-btn')) {
    btn.addEventListener('click', () => {
      state.mailFolder = btn.dataset.mailFolder || 'inbox';
      state.selectedMailId = null;
      loadMail();
    });
  }

  byId('mail-search-input').addEventListener('input', (e) => {
    state.mailQuery = e.target.value;
    if (state.mailSearchDebounceTimer) window.clearTimeout(state.mailSearchDebounceTimer);
    state.mailSearchDebounceTimer = window.setTimeout(() => {
      loadMail();
    }, 200);
  });

  byId('mail-action-reply-btn').addEventListener('click', () => {
    const active = getSelectedMail();
    if (!active) return;
    const rawSubj = active.subject || '';
    const replySubj = /^re:/i.test(rawSubj) ? rawSubj : `Re: ${rawSubj}`;
    const quoted = `\n\n--- ${active.from_name || active.from_address} (${formatTimestamp(active.created_at)}) ---\n${active.body || ''}`;
    openMailComposeDialog({
      to: active.from_address,
      subject: replySubj,
      body: quoted,
      threadId: active.thread_id,
    });
  });

  byId('mail-action-edit-draft-btn').addEventListener('click', () => {
    const active = getSelectedMail();
    if (!active) return;
    openMailComposeDialog({
      to: (active.to || []).join(', '),
      cc: (active.cc || []).join(', '),
      bcc: (active.bcc || []).join(', '),
      subject: active.subject || '',
      body: active.body || '',
      threadId: active.thread_id,
      draftId: active.id,
      attachments: active.attachments || [],
    });
  });

  byId('mail-action-star-btn').addEventListener('click', async () => {
    const active = getSelectedMail();
    if (!active) return;
    try {
      await apiRequest(`/api/mail/${encodeURIComponent(active.id)}`, {
        method: 'PATCH',
        body: { starred: !active.starred },
      });
      await loadMail();
    } catch (err) {
      showToast(`Mail update failed: ${err.message}`, 'danger');
    }
  });

  byId('mail-action-read-btn').addEventListener('click', async () => {
    const active = getSelectedMail();
    if (!active) return;
    try {
      await apiRequest(`/api/mail/${encodeURIComponent(active.id)}`, {
        method: 'PATCH',
        body: { read: !active.read },
      });
      await loadMail();
    } catch (err) {
      showToast(`Mail update failed: ${err.message}`, 'danger');
    }
  });

  byId('mail-action-archive-btn').addEventListener('click', async () => {
    const active = getSelectedMail();
    if (!active) return;
    try {
      await apiRequest(`/api/mail/${encodeURIComponent(active.id)}`, {
        method: 'PATCH',
        body: { folder: 'archive' },
      });
      showToast(state.lang === 'zh' ? '邮件已归档' : 'Email archived.', 'info');
      await loadMail();
    } catch (err) {
      showToast(`Archive failed: ${err.message}`, 'danger');
    }
  });

  byId('mail-action-delete-btn').addEventListener('click', async () => {
    const active = getSelectedMail();
    if (!active) return;
    try {
      const res = await apiRequest(`/api/mail/${encodeURIComponent(active.id)}`, {
        method: 'DELETE',
      });
      showToast(
        res && res.permanently_deleted
          ? state.lang === 'zh'
            ? '邮件已永久删除'
            : 'Email permanently deleted.'
          : state.lang === 'zh'
            ? '邮件已移入废纸篓'
            : 'Email moved to Trash.',
        'info',
      );
      state.selectedMailId = null;
      await loadMail();
    } catch (err) {
      showToast(`Delete failed: ${err.message}`, 'danger');
    }
  });

  byId('mail-action-to-omlx-btn')?.addEventListener('click', () => {
    const active = getSelectedMail();
    if (!active) return;
    const subject = active.subject || '(no subject)';
    const sender = active.from_name || active.from_address || '';
    const suggestedInstruction =
      state.lang === 'zh'
        ? `请基于这封来自 ${sender} 的邮件「${subject}」梳理核心要点，并起草一封专业、简洁的回复草稿与待确认清单。`
        : `Summarize the key points of this email from ${sender} ("${subject}") and draft a concise, professional reply with open questions.`;
    switchView('today');
    personalDesk?.prefillContext?.({
      mailId: active.id,
      label: subject,
      suggestedKind: 'email_reply',
      suggestedInstruction,
    });
    showToast(
      state.lang === 'zh'
        ? `✨ 已将邮件「${subject}」填入助理对话`
        : `✨ Loaded email "${subject}" into Agent Thread.`,
      'info',
    );
  });

  byId('mail-action-to-task-btn').addEventListener('click', async () => {
    const active = getSelectedMail();
    if (!active) return;
    try {
      const res = await apiRequest(`/api/mail/${encodeURIComponent(active.id)}/to-task`, {
        method: 'POST',
      });
      const title = (res && res.task && res.task.title) || active.subject;
      showToast(
        state.lang === 'zh'
          ? `✅ 已将邮件转为看板任务「${title}」`
          : `✅ Converted email to Kanban task '${title}'.`,
        'ok',
      );
      await Promise.all([loadTasks(), loadMail()]);
    } catch (err) {
      showToast(`Convert to task failed: ${err.message}`, 'danger');
    }
  });

  byId('mail-action-forward-btn').addEventListener('click', async () => {
    const active = getSelectedMail();
    const channelId = byId('mail-forward-channel-select').value;
    if (!active || !channelId) return;
    try {
      await apiRequest(`/api/mail/${encodeURIComponent(active.id)}/forward-channel`, {
        method: 'POST',
        body: { channel_id: channelId },
      });
      showToast(
        state.lang === 'zh'
          ? `💬 已将邮件转发至频道 #${channelId}`
          : `💬 Forwarded email to channel #${channelId}.`,
        'ok',
      );
      await loadMessages();
    } catch (err) {
      showToast(`Forward to channel failed: ${err.message}`, 'danger');
    }
  });

  byId('mail-download-ics-btn').addEventListener('click', () => {
    const active = getSelectedMail();
    if (!active || !active.ics_content) return;
    const blob = new Blob([active.ics_content], { type: 'text/calendar;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const link = el('a', { href: url, download: `${active.id}.ics` });
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
  });

  // Compose Dialog handlers
  const composeDialog = byId('mail-compose-dialog');
  composeDialog.addEventListener('close', () => {
    composeDialog.returnValue = '';
    setBanner('mail-compose-banner', '');
    flushDeferredToasts();
  });

  byId('mail-compose-cancel-btn').addEventListener('click', () => {
    composeDialog.close('cancel');
  });

  byId('mail-compose-file-input').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    e.target.value = '';
    if (!file) return;
    const statusEl = byId('mail-compose-upload-status');
    statusEl.textContent =
      state.lang === 'zh'
        ? `正在上传 ${file.name} (${formatBytes(file.size)})...`
        : `Uploading ${file.name} (${formatBytes(file.size)})...`;
    try {
      const uploaded = await streamUploadFile(file);
      if (uploaded) {
        state.mailComposeAttachments.push({
          blob_id: uploaded.blob_id,
          filename: uploaded.filename,
          content_type: uploaded.content_type,
          size_bytes: uploaded.size_bytes,
          sha256_hex: uploaded.sha256_hex,
        });
        renderMailComposeAttachments();
        statusEl.textContent = state.lang === 'zh' ? '附件已添加' : 'Attachment ready.';
      }
    } catch (err) {
      statusEl.textContent = '';
      setBanner('mail-compose-banner', `✕ ${err.message}`, 'danger');
    }
  });

  byId('mail-save-draft-btn').addEventListener('click', async () => {
    setBanner('mail-compose-banner', '');
    try {
      const res = await apiRequest('/api/mail/drafts', {
        method: 'POST',
        body: collectMailComposePayload(),
      });
      if (res && res.message && res.message.id) {
        state.mailComposeDraftId = res.message.id;
      }
      composeDialog.close('draft_saved');
      showToast(state.lang === 'zh' ? '草稿已保存' : 'Draft saved.', 'ok');
      await loadMail();
    } catch (err) {
      setBanner('mail-compose-banner', `✕ ${err.message}`, 'danger');
    }
  });

  byId('mail-compose-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('mail-compose-banner', '');
    const payload = collectMailComposePayload();
    if (payload.to.length === 0) {
      setBanner(
        'mail-compose-banner',
        state.lang === 'zh' ? '请至少填写一个收件人邮箱。' : 'Enter at least one recipient email address.',
        'warn',
      );
      return;
    }
    try {
      const res = await apiRequest('/api/mail/send', {
        method: 'POST',
        body: payload,
      });
      composeDialog.close('sent');
      const extStatus = res && res.external_delivery && res.external_delivery.status;
      showToast(
        state.lang === 'zh'
          ? `✉️ 邮件已发送${extStatus ? ` (${extStatus})` : ''}`
          : `✉️ Email sent${extStatus ? ` (${extStatus})` : ''}.`,
        extStatus === 'failed_smtp' ? 'warn' : 'ok',
      );
      await loadMail();
    } catch (err) {
      setBanner('mail-compose-banner', `✕ ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 4: SHARED TEAM DRIVE (Folders & Streaming 64 MiB Content-Addressed Files)
// ============================================================================

async function loadDrive() {
  if (!state.auth.authenticated) return;
  try {
    const fileParams = new URLSearchParams();
    if (state.selectedDriveFolderId) {
      fileParams.set('folder_id', state.selectedDriveFolderId);
    }
    if (state.driveQuery.trim()) {
      fileParams.set('q', state.driveQuery.trim());
    }
    const qs = fileParams.toString();
    const filesUrl = qs ? `/api/drive/files?${qs}` : '/api/drive/files';
    const [folderData, fileData] = await Promise.all([
      apiRequest('/api/drive/folders'),
      apiRequest(filesUrl),
    ]);
    state.driveFolders = extractList(folderData, ['folders', 'items']);
    state.driveFiles = extractList(fileData, ['files', 'items']);
    if (
      state.selectedDriveFolderId &&
      !state.driveFolders.some((f) => f.id === state.selectedDriveFolderId)
    ) {
      state.selectedDriveFolderId = '';
    }
    renderDriveView();
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load Team Drive: ${err.message}`, 'danger');
  }
}

function driveScopeLabel(scope) {
  if (scope === 'department') return t('drive.scopeDepartment');
  if (scope === 'personal') return t('drive.scopePersonal');
  return t('drive.scopeCompany');
}

const DRIVE_PREVIEW_TEXT_TYPES = new Set(['text/plain', 'text/markdown', 'application/json']);
const DRIVE_PREVIEW_IMAGE_TYPES = new Set(['image/png', 'image/jpeg', 'image/webp', 'image/gif']);
const DRIVE_FORBIDDEN_INLINE_EXTS = /\.(html?|xhtml|svg|xml|m?js|cjs|css)$/i;
const DRIVE_PREVIEW_MAX_TEXT_BYTES = 512 * 1024;
const DRIVE_PREVIEW_MAX_IMAGE_BYTES = 8 * 1024 * 1024;

function classifyDrivePreviewKind(file) {
  const filename = String(file?.filename || '');
  if (DRIVE_FORBIDDEN_INLINE_EXTS.test(filename)) return 'blocked';
  const rawMime = String(file?.content_type || '').split(';')[0].trim().toLowerCase();
  if (DRIVE_PREVIEW_IMAGE_TYPES.has(rawMime)) return 'image';
  if (rawMime === 'text/markdown') return 'markdown';
  if (DRIVE_PREVIEW_TEXT_TYPES.has(rawMime)) return 'text';
  return 'blocked';
}

function cleanupDrivePreviewResources() {
  state.drivePreviewGen += 1;
  if (state.drivePreviewAbortController) {
    state.drivePreviewAbortController.abort();
    state.drivePreviewAbortController = null;
  }
  if (state.drivePreviewObjectUrl) {
    URL.revokeObjectURL(state.drivePreviewObjectUrl);
    state.drivePreviewObjectUrl = null;
  }
}

async function readResponseBytesBounded(resp, maxBytes) {
  const clHeader = resp.headers?.get?.('content-length');
  if (clHeader !== null && clHeader !== undefined && clHeader !== '') {
    const parsedLen = Number(clHeader);
    if (Number.isFinite(parsedLen) && parsedLen > maxBytes) {
      return { tooLarge: true, bytes: null };
    }
  }
  if (resp.body && typeof resp.body.getReader === 'function') {
    const reader = resp.body.getReader();
    const chunks = [];
    let total = 0;
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        if (!value) continue;
        total += value.byteLength;
        if (total > maxBytes) {
          await reader.cancel().catch(() => {});
          return { tooLarge: true, bytes: null };
        }
        chunks.push(value);
      }
    } finally {
      reader.releaseLock?.();
    }
    const merged = new Uint8Array(total);
    let offset = 0;
    for (const ch of chunks) {
      merged.set(ch, offset);
      offset += ch.byteLength;
    }
    return { tooLarge: false, bytes: merged };
  }
  const buf = new Uint8Array(await resp.arrayBuffer());
  if (buf.byteLength > maxBytes) {
    return { tooLarge: true, bytes: null };
  }
  return { tooLarge: false, bytes: buf };
}

function renderDrivePreviewNotice(stage, message, fileUrl, filename) {
  stage.replaceChildren(
    el(
      'div',
      { className: 'drive-preview-blocked' },
      el('p', { text: message }),
      el('a', {
        className: 'btn btn-primary btn-sm',
        href: fileUrl,
        download: filename || 'download',
        text: `⬇ ${t('drive.downloadBtn')}`,
      }),
    ),
  );
}

function openDriveRenameDialog(folder) {
  const dialog = byId('drive-rename-dialog');
  const input = byId('drive-rename-input');
  const errEl = byId('drive-rename-error');
  const submitBtn = byId('drive-rename-form')?.querySelector('button[type="submit"]');
  if (!dialog || !input || !folder?.id) return;
  state.driveRenameFolderId = folder.id;
  state.driveRenameGen += 1;
  input.value = folder.name || '';
  if (submitBtn) submitBtn.disabled = false;
  if (errEl) {
    errEl.hidden = true;
    errEl.textContent = '';
  }
  dialog.returnValue = '';
  if (!dialog.open) dialog.showModal();
  input.focus();
  input.select();
}

async function openDrivePreviewDialog(file) {
  const dialog = byId('drive-preview-dialog');
  const titleEl = byId('drive-preview-title');
  const mimeEl = byId('drive-preview-mime');
  const sizeEl = byId('drive-preview-size');
  const dlLink = byId('drive-preview-download');
  const stage = byId('drive-preview-stage');
  if (!dialog || !stage || !file) return;

  cleanupDrivePreviewResources();
  const gen = state.drivePreviewGen;
  const ownerSnapshot = currentOwnerKey();

  const fileUrl = `/api/files/${encodeURIComponent(file.blob_id)}`;
  const declaredMime = String(file.content_type || 'application/octet-stream')
    .split(';')[0]
    .trim()
    .toLowerCase();
  const maxSizeBytes = Number(file.size_bytes || 0);
  titleEl.textContent = file.filename || file.id;
  mimeEl.textContent = declaredMime;
  sizeEl.textContent = formatBytes(file.size_bytes);
  dlLink.href = fileUrl;
  dlLink.download = file.filename || 'download';

  const previewKind = classifyDrivePreviewKind(file);
  stage.replaceChildren();
  dialog.returnValue = '';
  if (!dialog.open) dialog.showModal();

  if (previewKind === 'blocked') {
    renderDrivePreviewNotice(
      stage,
      state.lang === 'zh'
        ? `为保障安全，不支持在线预览 ${declaredMime} 文件（严禁内联 SVG/HTML/脚本）。请下载后使用本地应用打开。`
        : `Inline preview is disabled for ${declaredMime} for security (SVG/HTML/active content never rendered inline). Please download to view locally.`,
      fileUrl,
      file.filename,
    );
    return;
  }

  const maxAllowed = previewKind === 'image' ? DRIVE_PREVIEW_MAX_IMAGE_BYTES : DRIVE_PREVIEW_MAX_TEXT_BYTES;
  if (maxSizeBytes > maxAllowed) {
    renderDrivePreviewNotice(
      stage,
      state.lang === 'zh'
        ? `文件过大（超过 ${formatBytes(maxAllowed)} 预览上限），请直接下载查看。`
        : `File exceeds inline preview limit (${formatBytes(maxAllowed)}). Please download to view.`,
      fileUrl,
      file.filename,
    );
    return;
  }

  stage.replaceChildren(
    el('p', {
      className: 'muted-text',
      text: state.lang === 'zh' ? '正在加载安全预览…' : 'Loading safe preview…',
    }),
  );

  const controller = new AbortController();
  state.drivePreviewAbortController = controller;
  try {
    const resp = await fetch(`${window.location.origin}${fileUrl}`, {
      credentials: 'same-origin',
      signal: controller.signal,
    });
    if (gen !== state.drivePreviewGen || currentOwnerKey() !== ownerSnapshot) return;
    if (resp.status === 401) {
      dialog.close();
      state.auth.authenticated = false;
      state.landingAppliedForUser = null;
      disconnectWorkspaceWebSocket(true);
      resetNotifications();
      personalDesk?.reset();
      settingsCenter?.reset();
      openAuthDialog();
      return;
    }
    if (!resp.ok) throw new Error(`HTTP ${resp.status}`);

    const respMime = String(resp.headers.get('content-type') || '')
      .split(';')[0]
      .trim()
      .toLowerCase();
    const expectedImage = previewKind === 'image' && DRIVE_PREVIEW_IMAGE_TYPES.has(respMime);
    const expectedText =
      (previewKind === 'text' || previewKind === 'markdown') && DRIVE_PREVIEW_TEXT_TYPES.has(respMime);
    if (!expectedImage && !expectedText) {
      mimeEl.textContent = respMime || declaredMime;
      renderDrivePreviewNotice(
        stage,
        state.lang === 'zh'
          ? `服务端返回类型 ${respMime || 'unknown'} 不在安全内联预览白名单内，已强制转为下载。`
          : `Server returned Content-Type ${respMime || 'unknown'}, which is not allowed for inline preview. Download only.`,
        fileUrl,
        file.filename,
      );
      return;
    }

    const { tooLarge, bytes } = await readResponseBytesBounded(resp, maxAllowed);
    if (gen !== state.drivePreviewGen || currentOwnerKey() !== ownerSnapshot) return;
    if (tooLarge || !bytes) {
      renderDrivePreviewNotice(
        stage,
        state.lang === 'zh'
          ? `文件内容超过 ${formatBytes(maxAllowed)} 安全预览上限，请直接下载查看。`
          : `Response exceeded inline preview limit (${formatBytes(maxAllowed)}). Please download to view.`,
        fileUrl,
        file.filename,
      );
      return;
    }

    mimeEl.textContent = respMime;
    if (expectedImage) {
      const blob = new Blob([bytes], { type: respMime });
      const objectUrl = URL.createObjectURL(blob);
      if (gen !== state.drivePreviewGen) {
        URL.revokeObjectURL(objectUrl);
        return;
      }
      state.drivePreviewObjectUrl = objectUrl;
      stage.replaceChildren(
        el('img', {
          className: 'drive-preview-img',
          src: objectUrl,
          alt: file.filename || 'Image preview',
        }),
      );
      return;
    }

    const text = new TextDecoder('utf-8', { fatal: false }).decode(bytes);
    if (respMime === 'text/markdown' || previewKind === 'markdown') {
      const mdWrap = el('div', { className: 'doc-md-preview pd-ag-md-body' });
      const nodes = renderSafeMarkdownNodes(text, {
        tr: (zh, en) => (state.lang === 'zh' ? zh : en),
      });
      mdWrap.replaceChildren(...nodes);
      stage.replaceChildren(mdWrap);
    } else {
      let displayText = text;
      if (respMime === 'application/json') {
        try {
          displayText = JSON.stringify(JSON.parse(text), null, 2);
        } catch {
          // Keep raw text if invalid JSON
        }
      }
      stage.replaceChildren(el('pre', { className: 'code-block', text: displayText }));
    }
  } catch (err) {
    if (err && err.name === 'AbortError') return;
    if (gen !== state.drivePreviewGen) return;
    if (state.drivePreviewObjectUrl) {
      URL.revokeObjectURL(state.drivePreviewObjectUrl);
      state.drivePreviewObjectUrl = null;
    }
    stage.replaceChildren(
      el('p', { className: 'muted-text', text: `Preview failed: ${err.message}` }),
    );
  } finally {
    if (state.drivePreviewAbortController === controller) {
      state.drivePreviewAbortController = null;
    }
  }
}

function renderDriveView() {
  const folderListEl = byId('drive-folder-list');
  const allBtn = el(
    'li',
    null,
    el(
      'button',
      {
        type: 'button',
        className: 'channel-btn',
        'aria-current': state.selectedDriveFolderId === '' ? 'true' : 'false',
        onClick: () => {
          state.selectedDriveFolderId = '';
          loadDrive();
        },
      },
      el('span', { text: `📂 ${t('drive.allFiles')}` }),
    ),
  );

  const folderItems = state.driveFolders.map((folder) => {
    const isSelected = state.selectedDriveFolderId === folder.id;
    return el(
      'li',
      { className: 'drive-folder-row' },
      el(
        'button',
        {
          type: 'button',
          className: 'channel-btn',
          'aria-current': isSelected ? 'true' : 'false',
          onClick: () => {
            state.selectedDriveFolderId = folder.id;
            loadDrive();
          },
        },
        el('span', { text: `📁 ${folder.name}` }),
        el('span', { className: 'badge-neutral', text: driveScopeLabel(folder.scope) }),
      ),
      el(
        'div',
        { className: 'drive-folder-actions' },
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-xs',
          'aria-label': `Rename folder ${folder.name}`,
          title: state.lang === 'zh' ? '重命名文件夹' : 'Rename folder',
          text: '✎',
          onClick: () => openDriveRenameDialog(folder),
        }),
        el('button', {
          type: 'button',
          className: 'btn btn-danger-outline btn-xs',
          'aria-label': `Delete folder ${folder.name}`,
          text: '×',
          onClick: async () => {
            try {
              await apiRequest(`/api/drive/folders/${encodeURIComponent(folder.id)}`, {
                method: 'DELETE',
              });
              showToast(
                state.lang === 'zh' ? `已删除文件夹「${folder.name}」` : `Deleted folder '${folder.name}'.`,
                'info',
              );
              if (state.selectedDriveFolderId === folder.id) {
                state.selectedDriveFolderId = '';
              }
              await loadDrive();
            } catch (err) {
              showToast(err.message, 'danger');
            }
          },
        }),
      ),
    );
  });

  folderListEl.replaceChildren(allBtn, ...folderItems);

  const activeFolder = state.driveFolders.find((f) => f.id === state.selectedDriveFolderId);
  byId('drive-active-folder-title').textContent = activeFolder
    ? `${activeFolder.name} (${driveScopeLabel(activeFolder.scope)})`
    : t('drive.allFiles');
  byId('drive-files-count').textContent = String(state.driveFiles.length);

  const tbody = byId('drive-files-tbody');
  if (state.driveFiles.length === 0) {
    tbody.replaceChildren(
      el(
        'tr',
        null,
        el('th', { scope: 'row', text: '—' }),
        el('td', { colspan: '5', className: 'muted-text', text: t('drive.emptyFiles') }),
      ),
    );
    return;
  }

  tbody.replaceChildren(
    ...state.driveFiles.map((file) => {
      const moveSel = el(
        'select',
        {
          className: 'select-compact',
          'aria-label': `Move ${file.filename} to folder`,
          onChange: async (e) => {
            const targetFolder = e.target.value;
            if (!targetFolder || targetFolder === file.folder_id) return;
            try {
              await apiRequest(`/api/drive/files/${encodeURIComponent(file.id)}`, {
                method: 'PATCH',
                body: { folder_id: targetFolder },
              });
              showToast(
                state.lang === 'zh' ? `已移动文件「${file.filename}」` : `Moved '${file.filename}'.`,
                'ok',
              );
              await loadDrive();
            } catch (err) {
              showToast(`Move failed: ${err.message}`, 'danger');
              e.target.value = file.folder_id;
            }
          },
        },
        ...state.driveFolders.map((f) =>
          el('option', {
            value: f.id,
            selected: f.id === file.folder_id,
            text: f.name,
          }),
        ),
      );

      const isHi = state.highlightedDriveFileId === file.id;
      return el(
        'tr',
        { className: isHi ? 'drive-file-highlight' : '' },
        el(
          'th',
          { scope: 'row' },
          el(
            'div',
            { className: 'drive-file-meta' },
            el('strong', { text: file.filename }),
            file.description ? el('span', { className: 'muted-text', text: file.description }) : null,
          ),
        ),
        el('td', { className: 'tabular', text: formatBytes(file.size_bytes) }),
        el('td', { text: resolveUserName(file.uploaded_by) }),
        el('td', {
          className: 'hash-cell',
          title: file.sha256_hex || '',
          text: shortHash(file.sha256_hex, 12),
        }),
        el('td', null, moveSel),
        el(
          'td',
          null,
          el(
            'div',
            { className: 'btn-group' },
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              text: t('drive.previewBtn'),
              onClick: () => openDrivePreviewDialog(file),
            }),
            el('a', {
              className: 'btn btn-secondary btn-xs',
              href: `/api/files/${encodeURIComponent(file.blob_id)}`,
              download: file.filename || 'download',
              target: '_blank',
              rel: 'noopener noreferrer',
              text: t('drive.downloadBtn'),
            }),
            el('button', {
              type: 'button',
              className: 'btn btn-danger-outline btn-xs',
              text: t('common.delete'),
              onClick: async () => {
                try {
                  await apiRequest(`/api/drive/files/${encodeURIComponent(file.id)}`, {
                    method: 'DELETE',
                  });
                  showToast(
                    state.lang === 'zh' ? `已删除文件「${file.filename}」` : `Deleted '${file.filename}'.`,
                    'info',
                  );
                  await loadDrive();
                } catch (err) {
                  showToast(`Delete failed: ${err.message}`, 'danger');
                }
              },
            }),
          ),
        ),
      );
    }),
  );
}

function initDriveHandlers() {
  byId('drive-refresh-btn').addEventListener('click', () => loadDrive());
  const previewDialog = byId('drive-preview-dialog');
  previewDialog?.addEventListener('close', () => {
    cleanupDrivePreviewResources();
    const stage = byId('drive-preview-stage');
    if (stage) stage.replaceChildren();
    previewDialog.returnValue = '';
  });
  byId('drive-preview-close-btn')?.addEventListener('click', () => previewDialog?.close());

  const renameDialog = byId('drive-rename-dialog');
  const renameForm = byId('drive-rename-form');
  const renameSubmitBtn = renameForm?.querySelector('button[type="submit"]');
  renameDialog?.addEventListener('close', () => {
    state.driveRenameGen += 1;
    state.driveRenameFolderId = null;
    if (renameSubmitBtn) renameSubmitBtn.disabled = false;
    renameDialog.returnValue = '';
  });
  byId('drive-rename-cancel-btn')?.addEventListener('click', () => renameDialog?.close());
  renameForm?.addEventListener('submit', async (e) => {
    e.preventDefault();
    const folderId = state.driveRenameFolderId;
    const nextName = byId('drive-rename-input')?.value.trim() || '';
    const errEl = byId('drive-rename-error');
    if (!folderId || !nextName) return;
    if (renameSubmitBtn?.disabled) return;
    const gen = ++state.driveRenameGen;
    if (renameSubmitBtn) renameSubmitBtn.disabled = true;
    try {
      await apiRequest(`/api/drive/folders/${encodeURIComponent(folderId)}`, {
        method: 'PATCH',
        body: { name: nextName },
      });
      if (gen !== state.driveRenameGen) return;
      renameDialog?.close();
      state.driveRenameFolderId = null;
      await loadDrive();
      showToast(
        state.lang === 'zh' ? `已重命名文件夹为「${nextName}」` : `Renamed folder to '${nextName}'.`,
        'ok',
      );
    } catch (err) {
      if (gen !== state.driveRenameGen) return;
      if (errEl) {
        errEl.textContent = err.message;
        errEl.hidden = false;
      }
    } finally {
      if (gen === state.driveRenameGen && renameSubmitBtn) {
        renameSubmitBtn.disabled = false;
      }
    }
  });

  byId('toggle-new-drive-folder-btn').addEventListener('click', () => {
    const f = byId('new-drive-folder-form');
    f.hidden = !f.hidden;
    if (!f.hidden) byId('new-drive-folder-name').focus();
  });

  byId('cancel-new-drive-folder-btn').addEventListener('click', () => {
    byId('new-drive-folder-form').hidden = true;
  });

  byId('new-drive-folder-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const name = byId('new-drive-folder-name').value.trim();
    const scope = byId('new-drive-folder-scope').value || 'company';
    if (!name) return;
    try {
      const res = await apiRequest('/api/drive/folders', {
        method: 'POST',
        body: { name, scope },
      });
      byId('new-drive-folder-name').value = '';
      byId('new-drive-folder-form').hidden = true;
      if (res && res.folder && res.folder.id) {
        state.selectedDriveFolderId = res.folder.id;
      }
      await loadDrive();
      showToast(
        state.lang === 'zh' ? `已创建文件夹「${name}」` : `Created Drive folder '${name}'.`,
        'ok',
      );
    } catch (err) {
      showToast(`Create folder failed: ${err.message}`, 'danger');
    }
  });

  let driveSearchTimer = null;
  byId('drive-search-input').addEventListener('input', (e) => {
    state.driveQuery = e.target.value;
    if (driveSearchTimer) window.clearTimeout(driveSearchTimer);
    driveSearchTimer = window.setTimeout(() => loadDrive(), 180);
  });

  byId('drive-upload-input').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    e.target.value = '';
    if (!file) return;

    const targetFolderId =
      state.selectedDriveFolderId || (state.driveFolders[0] && state.driveFolders[0].id);
    if (!targetFolderId) {
      showToast(
        state.lang === 'zh' ? '请先创建一个云盘文件夹。' : 'Create a Drive folder first.',
        'warn',
      );
      return;
    }

    const statusEl = byId('drive-upload-status');
    statusEl.textContent =
      state.lang === 'zh'
        ? `正在流式上传 ${file.name} (${formatBytes(file.size)})...`
        : `Streaming upload ${file.name} (${formatBytes(file.size)})...`;

    try {
      const uploaded = await streamUploadFile(file);
      if (!uploaded) throw new Error('Server did not return uploaded blob metadata.');
      const description = byId('drive-upload-desc').value.trim();
      await apiRequest('/api/drive/files', {
        method: 'POST',
        body: {
          folder_id: targetFolderId,
          blob_id: uploaded.blob_id,
          filename: uploaded.filename,
          content_type: uploaded.content_type,
          size_bytes: uploaded.size_bytes,
          sha256_hex: uploaded.sha256_hex,
          description,
        },
      });
      byId('drive-upload-desc').value = '';
      statusEl.textContent =
        state.lang === 'zh'
          ? `✓ 已上传 ${uploaded.filename} (${shortHash(uploaded.sha256_hex, 10)})`
          : `✓ Uploaded ${uploaded.filename} (${shortHash(uploaded.sha256_hex, 10)})`;
      showToast(
        state.lang === 'zh' ? `文件「${uploaded.filename}」已上传至云盘` : `Uploaded '${uploaded.filename}' to Drive.`,
        'ok',
      );
      await loadDrive();
    } catch (err) {
      statusEl.textContent = '';
      showToast(`Drive upload failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// VIEW 10: SERVERS, DOMAINS & MAIL SERVER OPS + AGENT AUTO-OPS (#view-infra)
// ============================================================================

async function loadInfraData(syncForms = true) {
  if (!state.auth.authenticated || !isOperatorOrAdmin()) return;
  try {
    const tasks = [
      apiRequest('/api/infra/domains'),
      apiRequest('/api/infra/servers'),
    ];
    if (isAdminOrOwner()) {
      tasks.push(apiRequest('/api/admin/mail-server'));
      tasks.push(apiRequest('/api/admin/registration'));
    }
    const results = await Promise.all(tasks);
    state.infraDomains = extractList(results[0], ['domains', 'items']);
    state.infraServers = extractList(results[1], ['servers', 'items']);
    if (isAdminOrOwner()) {
      state.infraMailServer = results[2] && results[2].mail_server ? results[2].mail_server : results[2];
      state.infraRegistration = results[3] || null;
    } else {
      state.infraMailServer = null;
      state.infraRegistration = null;
    }
    renderInfraView(syncForms);
    renderHeaderAndRail();
  } catch (err) {
    showToast(`Failed to load infrastructure config: ${err.message}`, 'danger');
  }
}

function populateInfraFormsFromState() {
  const m = state.infraMailServer;
  if (m) {
    byId('infra-mail-mode').value = m.mode || 'internal_only';
    byId('infra-mail-domain').value = m.primary_domain || 'example.com';
    byId('infra-mail-from-addr').value = m.from_address || 'noreply@example.com';
    byId('infra-mail-from-name').value = m.from_name || 'Workdeck Mail';
    byId('infra-mail-smtp-host').value = m.smtp_host || '';
    byId('infra-mail-smtp-port').value = String(m.smtp_port ?? 587);
    byId('infra-mail-smtp-tls').value = m.smtp_tls || 'start_tls';
    byId('infra-mail-smtp-user').value = m.smtp_username || '';
    byId('infra-mail-smtp-pass').value = '';
    byId('infra-mail-clear-pw').checked = false;
    byId('infra-mail-imap-host').value = m.imap_host || '';
    byId('infra-mail-imap-port').value = String(m.imap_port ?? 993);
    byId('infra-mail-imap-tls').checked = m.imap_tls !== false;
  }

  const r = state.infraRegistration;
  if (r) {
    byId('infra-reg-mode').value = r.mode || 'invite_only';
    byId('infra-reg-domains').value = Array.isArray(r.allowed_domains)
      ? r.allowed_domains.join(', ')
      : '';
    byId('infra-reg-verify').checked = r.require_email_verification !== false;
    byId('infra-reg-default-role').value = r.default_role || 'member';
  }
}

function defaultServiceForServerRole(role) {
  if (role === 'mail_server') return 'mox';
  if (role === 'turn_relay') return 'coturn';
  if (role === 'web_proxy') return 'caddy';
  return 'workdeck';
}

function handleInfraConsentOutcome(actionLabel, outcome) {
  const status = outcome && (outcome.status || outcome.outcome);
  if (status === 'consent_required' || status === 'consentRequired' || status === 'pending_consent' || (outcome && outcome.prompt)) {
    const prompt = normalizePrompt(outcome.prompt || outcome);
    setBanner(
      'infra-feedback-banner',
      state.lang === 'zh'
        ? `⏳ ${actionLabel} 需要 L2 Ed25519 人工签批 — 已打开确认弹窗。`
        : `⏳ ${actionLabel} requires L2 Ed25519 HITL approval — opened consent dialog.`,
      'warn',
    );
    Promise.all([loadConsents(), loadAudit()]);
    openConsentDialog(prompt);
    return true;
  }
  return false;
}

async function triggerInfraSop(sopId, targetDomain) {
  const domain = (targetDomain || '').trim() || (state.infraDomains[0] && state.infraDomains[0].domain) || 'example.com';
  setBanner('infra-sop-banner', '');
  try {
    const res = await apiRequest('/api/sops/run', {
      method: 'POST',
      body: { sop_id: sopId, target: domain },
    });
    state.latestSopTrace = res.trace || res;
    const isSuspended = Boolean(res && res.suspended);
    state.infraLastSuspendedRunId = isSuspended && res.trace ? res.trace.run_id : null;
    byId('infra-open-sop-gates-btn').hidden = !isSuspended;

    setBanner(
      'infra-sop-banner',
      isSuspended
        ? state.lang === 'zh'
          ? `⏸ SOP ${sopId} (${domain}) 已在 human_gate 检查点挂起等待人工审批，点击右侧按钮前往审批并恢复执行。`
          : `⏸ SOP ${sopId} (${domain}) paused at human_gate checkpoint — review & approve to resume execution.`
        : state.lang === 'zh'
          ? `✓ SOP ${sopId} (${domain}) 已执行完成。`
          : `✓ SOP ${sopId} (${domain}) completed.`,
      isSuspended ? 'warn' : 'ok',
    );
    showToast(
      isSuspended
        ? state.lang === 'zh'
          ? `SOP ${sopId} 挂起在 human_gate 等待审批`
          : `SOP ${sopId} suspended at human_gate awaiting approval.`
        : `SOP ${sopId} completed.`,
      isSuspended ? 'warn' : 'ok',
    );
    await Promise.all([loadSops(), loadAudit(), loadSummary(), loadInfraData(false)]);
  } catch (err) {
    setBanner('infra-sop-banner', `✕ SOP ${sopId} failed: ${err.message}`, 'danger');
    showToast(`SOP ${sopId} failed: ${err.message}`, 'danger');
  }
}

function renderInfraView(syncForms = false) {
  const admin = isAdminOrOwner();
  const opOrAdmin = isOperatorOrAdmin();
  byId('infra-panel-a').hidden = !admin;
  byId('infra-operator-note').hidden = !opOrAdmin || admin;
  byId('infra-domain-form').hidden = !admin;
  byId('infra-server-form').hidden = !admin;

  if (syncForms && admin) {
    populateInfraFormsFromState();
  }

  // Panel A badges
  const m = state.infraMailServer;
  if (m) {
    const pwBadge = byId('infra-mail-pw-badge');
    const hasPw = Boolean(m.has_smtp_password);
    pwBadge.className = `status-pill ${hasPw ? 'status-ok' : 'status-neutral'}`;
    pwBadge.textContent = hasPw
      ? state.lang === 'zh'
        ? '已配置密码 (••••••)'
        : 'Password Stored (••••••)'
      : state.lang === 'zh'
        ? '未设置密码'
        : 'No Password';
    byId('infra-mail-clear-pw-wrap').hidden = !hasPw;

    const sent = Number(m.sent_count) || 0;
    const failed = Number(m.failed_count) || 0;
    const statsBadge = byId('infra-mail-stats-badge');
    statsBadge.className = `status-pill ${failed > 0 ? 'status-warn' : 'status-info'} tabular`;
    statsBadge.textContent =
      state.lang === 'zh'
        ? `已发送 ${sent} · 失败 ${failed}`
        : `Sent ${sent} · Failed ${failed}`;
  }

  // SOP Target Domain Selector
  const sopDomSel = byId('infra-sop-domain-select');
  const prevSopDom = sopDomSel.value;
  const domainChoices =
    state.infraDomains.length > 0
      ? state.infraDomains.map((d) => d.domain)
      : ['example.com'];
  sopDomSel.replaceChildren(
    ...domainChoices.map((dom) =>
      el('option', { value: dom, selected: dom === prevSopDom, text: dom }),
    ),
  );

  // Panel B: Managed Domains
  byId('infra-domains-count').textContent = String(state.infraDomains.length);
  const domainsEl = byId('infra-domains-list');
  if (state.infraDomains.length === 0) {
    domainsEl.replaceChildren(
      el('p', {
        className: 'muted-text',
        text:
          state.lang === 'zh'
            ? '暂无托管域名，可在上方表单中添加。'
            : 'No managed domains configured yet.',
      }),
    );
  } else {
    domainsEl.replaceChildren(
      ...state.infraDomains.map((dom) => {
        const audit = dom.last_audit || null;
        const score = audit ? Number(audit.health_score) : null;
        const scoreTone =
          score === null
            ? 'status-neutral'
            : score >= 100
              ? 'status-ok'
              : score >= 60
                ? 'status-warn'
                : 'status-danger';

        const pillarPill = (label, ok) => {
          if (audit === null) {
            return el('span', { className: 'status-pill status-neutral', text: `${label}: ?` });
          }
          return el('span', {
            className: `status-pill ${ok ? 'status-ok' : 'status-danger'}`,
            text: `${ok ? '✓' : '✕'} ${label}`,
          });
        };

        const records = Array.isArray(dom.records) ? dom.records : [];
        const tableCaptionId = `dns-caption-${dom.id}`;
        const recordsTable = el(
          'details',
          { open: true },
          el('summary', {
            className: 'muted-text',
            text:
              state.lang === 'zh'
                ? `DNS 解析记录 (${records.length} 条)`
                : `DNS Records (${records.length})`,
          }),
          el(
            'div',
            {
              tabIndex: '0',
              role: 'region',
              'aria-labelledby': tableCaptionId,
              className: 'table-wrapper',
            },
            el(
              'table',
              { className: 'audit-table dns-table' },
              el('caption', {
                id: tableCaptionId,
                text: `${dom.domain} DNS zone records`,
              }),
              el(
                'thead',
                null,
                el(
                  'tr',
                  null,
                  el('th', { scope: 'col', text: state.lang === 'zh' ? '类型' : 'Type' }),
                  el('th', { scope: 'col', text: state.lang === 'zh' ? '主机记录' : 'Name' }),
                  el('th', { scope: 'col', text: state.lang === 'zh' ? '记录值' : 'Value' }),
                  el('th', { scope: 'col', text: 'TTL' }),
                  el('th', { scope: 'col', text: state.lang === 'zh' ? 'Agent 托管' : 'Agent Managed' }),
                ),
              ),
              el(
                'tbody',
                null,
                ...(records.length > 0
                  ? records.map((rec) =>
                      el(
                        'tr',
                        null,
                        el('th', { scope: 'row', className: 'mono', text: rec.record_type || 'TXT' }),
                        el('td', { className: 'mono', text: rec.name || '@' }),
                        el('td', {
                          className: 'dns-value-cell',
                          text:
                            rec.priority !== undefined && rec.priority !== null
                              ? `${rec.priority} ${rec.value}`
                              : rec.value || '',
                        }),
                        el('td', { className: 'tabular mono', text: String(rec.ttl ?? 300) }),
                        el(
                          'td',
                          null,
                          el('span', {
                            className: `status-pill ${rec.managed_by_agent ? 'status-ok' : 'status-neutral'}`,
                            text: rec.managed_by_agent
                              ? state.lang === 'zh'
                                ? '🤖 Agent 托管'
                                : '🤖 Agent Managed'
                              : state.lang === 'zh'
                                ? '手动'
                                : 'Manual',
                          }),
                        ),
                      ),
                    )
                  : [
                      el(
                        'tr',
                        null,
                        el('th', { scope: 'row', text: '—' }),
                        el('td', {
                          colspan: '4',
                          className: 'muted-text',
                          text: state.lang === 'zh' ? '暂无解析记录' : 'No DNS records staged.',
                        }),
                      ),
                    ]),
              ),
            ),
          ),
        );

        const recs = audit && Array.isArray(audit.recommendations) ? audit.recommendations : [];
        const recsNode =
          recs.length > 0
            ? el(
                'ul',
                { className: 'infra-rec-list' },
                ...recs.map((r) => el('li', { text: r })),
              )
            : null;

        return el(
          'article',
          { className: 'infra-domain-card' },
          el(
            'div',
            { className: 'infra-domain-top' },
            el(
              'div',
              null,
              el(
                'div',
                { className: 'title-row' },
                el('strong', { className: 'mono', text: dom.domain }),
                el('span', {
                  className: `status-pill ${scoreTone} tabular`,
                  text:
                    score !== null
                      ? state.lang === 'zh'
                        ? `DNS 健康分 ${score}/100`
                        : `DNS Health ${score}/100`
                      : state.lang === 'zh'
                        ? '尚未体检'
                        : 'Not Audited',
                }),
                el('span', { className: 'badge-neutral mono', text: dom.dns_provider }),
                el('span', { className: 'badge-neutral mono', text: `DKIM: ${dom.dkim_selector}` }),
                dom.has_api_token
                  ? el('span', { className: 'status-pill status-ok', text: 'API Token ✓' })
                  : null,
              ),
              el('div', {
                className: 'muted-text mono',
                text: `IP ${dom.primary_host_ip} · Mail ${dom.mail_enabled ? 'ON' : 'OFF'} · Auto-TLS ${dom.auto_tls ? 'ON' : 'OFF'}${dom.dkim_rotated_at ? ` · DKIM rotated ${formatTimestamp(dom.dkim_rotated_at)}` : ''}`,
              }),
            ),
            el(
              'div',
              { className: 'infra-dns-pills' },
              pillarPill('Web', audit && audit.web_ok),
              pillarPill('MX', audit && audit.mx_ok),
              pillarPill('SPF', audit && audit.spf_ok),
              pillarPill('DKIM', audit && audit.dkim_ok),
              pillarPill('DMARC', audit && audit.dmarc_ok),
            ),
          ),
          recsNode,
          el(
            'div',
            { className: 'btn-group' },
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              text: t('infra.auditDnsBtn'),
              onClick: async () => {
                try {
                  const res = await apiRequest(
                    `/api/infra/domains/${encodeURIComponent(dom.id)}/audit`,
                    { method: 'POST' },
                  );
                  const newScore = res && res.audit ? res.audit.health_score : '?';
                  setBanner(
                    'infra-feedback-banner',
                    state.lang === 'zh'
                      ? `🔍 已完成 ${dom.domain} DNS 审计 (L0)：健康分 ${newScore}/100（Audit #${res.audit_seq ?? '—'}）。`
                      : `🔍 Audited ${dom.domain} DNS (L0): score ${newScore}/100 (Audit #${res.audit_seq ?? '—'}).`,
                    Number(newScore) >= 100 ? 'ok' : 'warn',
                  );
                  await Promise.all([loadInfraData(false), loadAudit()]);
                } catch (err) {
                  setBanner('infra-feedback-banner', `✕ Audit failed: ${err.message}`, 'danger');
                  showToast(err.message, 'danger');
                }
              },
            }),
            admin
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-primary btn-xs',
                  text: t('infra.autoFixDnsBtn'),
                  onClick: async () => {
                    try {
                      const res = await apiRequest(
                        `/api/infra/domains/${encodeURIComponent(dom.id)}/apply-dns`,
                        { method: 'POST' },
                      );
                      if (!handleInfraConsentOutcome(`infra.domain.apply_dns (${dom.domain})`, res)) {
                        await loadInfraData(false);
                      }
                    } catch (err) {
                      setBanner('infra-feedback-banner', `✕ Auto-fix DNS failed: ${err.message}`, 'danger');
                      showToast(err.message, 'danger');
                    }
                  },
                })
              : null,
            admin
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-amber btn-xs',
                  text: t('infra.rotateDkimBtn'),
                  onClick: async () => {
                    try {
                      const res = await apiRequest(
                        `/api/infra/domains/${encodeURIComponent(dom.id)}/rotate-dkim`,
                        { method: 'POST' },
                      );
                      if (!handleInfraConsentOutcome(`infra.mail.rotate_dkim (${dom.domain})`, res)) {
                        await loadInfraData(false);
                      }
                    } catch (err) {
                      setBanner('infra-feedback-banner', `✕ Rotate DKIM failed: ${err.message}`, 'danger');
                      showToast(err.message, 'danger');
                    }
                  },
                })
              : null,
            el('button', {
              type: 'button',
              className: 'btn btn-danger-outline btn-xs',
              text: t('infra.testL3ZoneBtn'),
              onClick: async () => {
                try {
                  await apiRequest('/api/infra/invoke', {
                    method: 'POST',
                    body: {
                      action: 'infra.domain.delete_zone',
                      params: { domain: dom.domain },
                    },
                  });
                } catch (err) {
                  setBanner(
                    'infra-feedback-banner',
                    state.lang === 'zh'
                      ? `🚫 Cordon L3 硬拒绝护栏生效（infra.domain.delete_zone）：${err.message} — 拒绝事件已写入 SHA-256 审计链。`
                      : `🚫 Cordon L3 Hard-Deny enforced (infra.domain.delete_zone): ${err.message} — denial recorded in SHA-256 audit chain.`,
                    'danger',
                  );
                  showToast(
                    state.lang === 'zh'
                      ? 'L3 硬拒绝护栏拦截了删除域名区域操作（已审计）'
                      : 'L3 Hard-Deny blocked DNS zone deletion (audited).',
                    'warn',
                  );
                  await loadAudit();
                }
              },
            }),
            admin
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-secondary btn-xs',
                  text: t('infra.editBtn'),
                  onClick: () => {
                    state.editingDomainId = dom.id;
                    byId('infra-dom-name').value = dom.domain || '';
                    byId('infra-dom-ip').value = dom.primary_host_ip || '';
                    byId('infra-dom-provider').value = dom.dns_provider || 'manual';
                    byId('infra-dom-zone-id').value = dom.zone_id || '';
                    byId('infra-dom-api-endpoint').value = dom.api_endpoint || '';
                    byId('infra-dom-api-token').value = '';
                    byId('infra-dom-mail-enabled').checked = Boolean(dom.mail_enabled);
                    byId('infra-dom-auto-tls').checked = Boolean(dom.auto_tls);
                    byId('infra-dom-reset-btn').hidden = false;
                    byId('infra-dom-name').focus();
                  },
                })
              : null,
            admin
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-danger-outline btn-xs',
                  text: t('common.delete'),
                  onClick: async () => {
                    try {
                      await apiRequest(`/api/infra/domains/${encodeURIComponent(dom.id)}`, {
                        method: 'DELETE',
                      });
                      showToast(
                        state.lang === 'zh' ? `已删除域名配置 ${dom.domain}` : `Deleted domain config ${dom.domain}.`,
                        'info',
                      );
                      await loadInfraData(false);
                    } catch (err) {
                      showToast(err.message, 'danger');
                    }
                  },
                })
              : null,
          ),
          recordsTable,
        );
      }),
    );
  }

  // Panel C: Managed Servers
  byId('infra-servers-count').textContent = String(state.infraServers.length);
  const serversEl = byId('infra-servers-list');
  if (state.infraServers.length === 0) {
    serversEl.replaceChildren(
      el('p', {
        className: 'muted-text',
        text:
          state.lang === 'zh'
            ? '暂无托管服务器节点。'
            : 'No managed servers registered yet.',
      }),
    );
  } else {
    serversEl.replaceChildren(
      ...state.infraServers.map((srv) => {
        const healthTone =
          srv.status === 'healthy'
            ? 'status-ok'
            : srv.status === 'degraded'
              ? 'status-warn'
              : srv.status === 'unreachable'
                ? 'status-danger'
                : 'status-neutral';

        const svcSelect = el(
          'select',
          {
            className: 'select-compact',
            'aria-label': `Service to restart on ${srv.name}`,
          },
          ...['mox', 'caddy', 'coturn', 'workdeck'].map((svc) =>
            el('option', {
              value: svc,
              selected: svc === defaultServiceForServerRole(srv.role),
              text: svc,
            }),
          ),
        );

        return el(
          'article',
          { className: 'infra-server-card' },
          el(
            'div',
            { className: 'title-row' },
            el('strong', { text: srv.name }),
            el('span', { className: `status-pill ${healthTone}`, text: srv.status || 'unknown' }),
            el('span', { className: 'badge-neutral mono', text: srv.role }),
            srv.tls_enabled ? el('span', { className: 'badge-neutral', text: 'TLS' }) : null,
          ),
          el('div', {
            className: 'muted-text mono tabular',
            text: `${srv.host}:${srv.port}${srv.last_latency_ms !== undefined && srv.last_latency_ms !== null ? ` · ${srv.last_latency_ms} ms` : ''}`,
          }),
          srv.health_url ? el('div', { className: 'muted-text mono', text: srv.health_url }) : null,
          srv.last_message
            ? el('p', {
                className: 'muted-text',
                text: `${srv.last_message}${srv.last_checked_at ? ` (${formatTimestamp(srv.last_checked_at)})` : ''}`,
              })
            : null,
          srv.notes ? el('p', { className: 'muted-text', text: srv.notes }) : null,
          el(
            'div',
            { className: 'infra-server-actions' },
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              text: t('infra.probeBtn'),
              onClick: async () => {
                try {
                  const res = await apiRequest(
                    `/api/infra/servers/${encodeURIComponent(srv.id)}/probe`,
                    { method: 'POST' },
                  );
                  const probe = res && res.probe ? res.probe : {};
                  setBanner(
                    'infra-feedback-banner',
                    `⚡ ${srv.name}: ${probe.status || 'probed'} (${probe.latency_ms ?? 0} ms) — ${probe.message || ''}`,
                    probe.status === 'healthy' ? 'ok' : probe.status === 'degraded' ? 'warn' : 'danger',
                  );
                  await loadInfraData(false);
                } catch (err) {
                  showToast(`Probe failed: ${err.message}`, 'danger');
                }
              },
            }),
            admin ? svcSelect : null,
            admin
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-amber btn-xs',
                  text: t('infra.restartServiceBtn'),
                  onClick: async () => {
                    const service = svcSelect.value || 'mox';
                    try {
                      const res = await apiRequest(
                        `/api/infra/servers/${encodeURIComponent(srv.id)}/restart-service`,
                        {
                          method: 'POST',
                          body: { service },
                        },
                      );
                      if (
                        !handleInfraConsentOutcome(
                          `infra.server.restart_service (${srv.name}:${service})`,
                          res,
                        )
                      ) {
                        await loadInfraData(false);
                      }
                    } catch (err) {
                      setBanner('infra-feedback-banner', `✕ Restart failed: ${err.message}`, 'danger');
                      showToast(err.message, 'danger');
                    }
                  },
                })
              : null,
            admin
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-secondary btn-xs',
                  text: t('infra.editBtn'),
                  onClick: () => {
                    state.editingServerId = srv.id;
                    byId('infra-srv-name').value = srv.name || '';
                    byId('infra-srv-role').value = srv.role || 'web_proxy';
                    byId('infra-srv-host').value = srv.host || '';
                    byId('infra-srv-port').value = String(srv.port ?? 443);
                    byId('infra-srv-health-url').value = srv.health_url || '';
                    byId('infra-srv-hook-url').value = srv.agent_hook_url || '';
                    byId('infra-srv-hook-secret').value = '';
                    byId('infra-srv-notes').value = srv.notes || '';
                    byId('infra-srv-tls').checked = Boolean(srv.tls_enabled);
                    byId('infra-srv-reset-btn').hidden = false;
                    byId('infra-srv-name').focus();
                  },
                })
              : null,
            admin
              ? el('button', {
                  type: 'button',
                  className: 'btn btn-danger-outline btn-xs',
                  text: t('common.delete'),
                  onClick: async () => {
                    try {
                      await apiRequest(`/api/infra/servers/${encodeURIComponent(srv.id)}`, {
                        method: 'DELETE',
                      });
                      showToast(
                        state.lang === 'zh' ? `已删除服务器「${srv.name}」` : `Deleted server '${srv.name}'.`,
                        'info',
                      );
                      await loadInfraData(false);
                    } catch (err) {
                      showToast(err.message, 'danger');
                    }
                  },
                })
              : null,
          ),
        );
      }),
    );
  }
}

function initInfraHandlers() {
  byId('infra-refresh-btn').addEventListener('click', () => loadInfraData(true));

  // Panel A1: Mail Server Save + Test
  byId('infra-mail-server-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('infra-mail-status-banner', '');
    const smtpPass = byId('infra-mail-smtp-pass').value;
    const payload = {
      mode: byId('infra-mail-mode').value,
      primary_domain: byId('infra-mail-domain').value.trim(),
      from_address: byId('infra-mail-from-addr').value.trim(),
      from_name: byId('infra-mail-from-name').value.trim(),
      smtp_host: byId('infra-mail-smtp-host').value.trim(),
      smtp_port: Number(byId('infra-mail-smtp-port').value) || 587,
      smtp_tls: byId('infra-mail-smtp-tls').value,
      smtp_username: byId('infra-mail-smtp-user').value.trim(),
      clear_smtp_password: Boolean(byId('infra-mail-clear-pw').checked),
      imap_host: byId('infra-mail-imap-host').value.trim(),
      imap_port: Number(byId('infra-mail-imap-port').value) || 993,
      imap_tls: Boolean(byId('infra-mail-imap-tls').checked),
    };
    if (smtpPass.trim()) {
      payload.smtp_password = smtpPass;
    }
    try {
      const res = await apiRequest('/api/admin/mail-server', {
        method: 'PUT',
        body: payload,
      });
      state.infraMailServer = res && res.mail_server ? res.mail_server : res;
      populateInfraFormsFromState();
      renderInfraView(false);
      setBanner(
        'infra-mail-status-banner',
        state.lang === 'zh' ? '✓ 企业邮件服务器配置已保存。' : '✓ Enterprise mail server configuration saved.',
        'ok',
      );
      showToast(state.lang === 'zh' ? '邮件服务器配置已保存' : 'Mail server config saved.', 'ok');
    } catch (err) {
      setBanner('infra-mail-status-banner', `✕ ${err.message}`, 'danger');
    }
  });

  byId('infra-mail-test-btn').addEventListener('click', async () => {
    setBanner(
      'infra-mail-status-banner',
      state.lang === 'zh' ? '正在测试 SMTP 连通性...' : 'Testing SMTP connection...',
      'info',
    );
    const testRecipient = byId('infra-mail-test-recipient').value.trim();
    try {
      const res = await apiRequest('/api/admin/mail-server/test', {
        method: 'POST',
        body: testRecipient ? { test_recipient: testRecipient } : {},
      });
      const ok = Boolean(res && res.ok);
      const latency = res && res.latency_ms !== undefined ? `${res.latency_ms} ms` : '—';
      const bannerTxt = res && res.banner ? ` · Banner: ${res.banner}` : '';
      setBanner(
        'infra-mail-status-banner',
        `${ok ? '✓' : '✕'} ${res && res.message ? res.message : ''} (${latency}${bannerTxt})`,
        ok ? 'ok' : 'danger',
      );
      await loadInfraData(false);
    } catch (err) {
      setBanner('infra-mail-status-banner', `✕ ${err.message}`, 'danger');
    }
  });

  // Panel A2: Registration Policy
  byId('infra-reg-policy-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    setBanner('infra-reg-status-banner', '');
    const domainsCsv = byId('infra-reg-domains').value
      .split(',')
      .map((s) => s.trim().toLowerCase())
      .filter(Boolean);
    try {
      const saved = await apiRequest('/api/admin/registration', {
        method: 'PUT',
        body: {
          mode: byId('infra-reg-mode').value,
          allowed_domains: domainsCsv,
          require_email_verification: Boolean(byId('infra-reg-verify').checked),
          default_role: byId('infra-reg-default-role').value,
        },
      });
      state.infraRegistration = saved;
      populateInfraFormsFromState();
      await loadAuthStatus();
      setBanner(
        'infra-reg-status-banner',
        state.lang === 'zh' ? '✓ 账号注册策略已更新并立即生效。' : '✓ Registration policy saved and applied.',
        'ok',
      );
      showToast(state.lang === 'zh' ? '注册策略已保存' : 'Registration policy saved.', 'ok');
    } catch (err) {
      setBanner('infra-reg-status-banner', `✕ ${err.message}`, 'danger');
    }
  });

  // Panel B: Upsert Managed Domain
  const resetDomainForm = () => {
    state.editingDomainId = null;
    byId('infra-dom-name').value = '';
    byId('infra-dom-ip').value = '198.51.100.10';
    byId('infra-dom-provider').value = 'manual';
    byId('infra-dom-zone-id').value = '';
    byId('infra-dom-api-endpoint').value = '';
    byId('infra-dom-api-token').value = '';
    byId('infra-dom-mail-enabled').checked = true;
    byId('infra-dom-auto-tls').checked = true;
    byId('infra-dom-reset-btn').hidden = true;
  };
  byId('infra-dom-reset-btn').addEventListener('click', resetDomainForm);

  byId('infra-domain-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const apiToken = byId('infra-dom-api-token').value.trim();
    const payload = {
      id: state.editingDomainId || undefined,
      domain: byId('infra-dom-name').value.trim(),
      primary_host_ip: byId('infra-dom-ip').value.trim(),
      dns_provider: byId('infra-dom-provider').value,
      zone_id: byId('infra-dom-zone-id').value.trim() || undefined,
      api_endpoint: byId('infra-dom-api-endpoint').value.trim() || undefined,
      api_token: apiToken || undefined,
      mail_enabled: Boolean(byId('infra-dom-mail-enabled').checked),
      auto_tls: Boolean(byId('infra-dom-auto-tls').checked),
    };
    try {
      await apiRequest('/api/infra/domains', {
        method: 'POST',
        body: payload,
      });
      resetDomainForm();
      await loadInfraData(false);
      showToast(state.lang === 'zh' ? '托管域名已保存' : 'Managed domain saved.', 'ok');
    } catch (err) {
      setBanner('infra-feedback-banner', `✕ ${err.message}`, 'danger');
      showToast(err.message, 'danger');
    }
  });

  // Panel C: Upsert Managed Server
  const resetServerForm = () => {
    state.editingServerId = null;
    byId('infra-srv-name').value = '';
    byId('infra-srv-role').value = 'web_proxy';
    byId('infra-srv-host').value = '';
    byId('infra-srv-port').value = '443';
    byId('infra-srv-health-url').value = '';
    byId('infra-srv-hook-url').value = '';
    byId('infra-srv-hook-secret').value = '';
    byId('infra-srv-notes').value = '';
    byId('infra-srv-tls').checked = true;
    byId('infra-srv-reset-btn').hidden = true;
  };
  byId('infra-srv-reset-btn').addEventListener('click', resetServerForm);

  byId('infra-server-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const hookSecret = byId('infra-srv-hook-secret').value.trim();
    const payload = {
      id: state.editingServerId || undefined,
      name: byId('infra-srv-name').value.trim(),
      role: byId('infra-srv-role').value,
      host: byId('infra-srv-host').value.trim(),
      port: Number(byId('infra-srv-port').value) || 443,
      health_url: byId('infra-srv-health-url').value.trim() || undefined,
      agent_hook_url: byId('infra-srv-hook-url').value.trim() || undefined,
      agent_hook_secret: hookSecret || undefined,
      tls_enabled: Boolean(byId('infra-srv-tls').checked),
      notes: byId('infra-srv-notes').value.trim(),
    };
    try {
      await apiRequest('/api/infra/servers', {
        method: 'POST',
        body: payload,
      });
      resetServerForm();
      await loadInfraData(false);
      showToast(state.lang === 'zh' ? '托管服务器已保存' : 'Managed server saved.', 'ok');
    } catch (err) {
      setBanner('infra-feedback-banner', `✕ ${err.message}`, 'danger');
      showToast(err.message, 'danger');
    }
  });

  // Panel C: Waybook Infra SOP Quick-Launch Buttons
  byId('infra-run-sop-setup-btn').addEventListener('click', () => {
    triggerInfraSop('infra-domain-mail-setup', byId('infra-sop-domain-select').value);
  });
  byId('infra-run-sop-dkim-btn').addEventListener('click', () => {
    triggerInfraSop('infra-mail-dkim-rotation', byId('infra-sop-domain-select').value);
  });
  byId('infra-open-sop-gates-btn').addEventListener('click', () => {
    switchView('copilot');
    const heading = byId('sop-pending-heading');
    if (heading) heading.scrollIntoView({ behavior: 'smooth', block: 'start' });
  });
}

// ============================================================================
// Bootstrap & Full Workspace Synchronization
// ============================================================================

async function loadSummary() {
  try {
    state.summary = await apiRequest('/api/workspace/summary');
    renderHeaderAndRail();
  } catch {
    // Handled by loadAuthStatus / apiRequest
  }
}

async function refreshAllData() {
  if (!state.auth.authenticated) return;
  await Promise.all([
    loadSummary(),
    loadDirectory(),
    loadChannels(),
    loadMessages({ reset: true }),
    loadMail(),
    loadDocs(),
    loadDrive(),
    loadTasks(),
    loadApprovals(),
    loadConsents(),
    loadCalendarEvents(),
    loadPanels(),
    loadActions(),
    loadCopilotStatus(),
    loadSops(),
    loadAudit(),
    loadNotifications(),
    isOperatorOrAdmin() ? loadInfraData(true) : Promise.resolve(),
  ]);
}

async function onAuthenticatedRefresh() {
  const status = await loadAuthStatus();
  if (!status.authenticated) {
    openAuthDialog();
    return;
  }
  const loadedSettings = await settingsCenter?.load?.();
  if (loadedSettings && !window.localStorage.getItem('workdeck-lang')) {
    const desiredLang =
      loadedSettings.preferences?.default_language ||
      loadedSettings.org_defaults?.default_language ||
      '';
    if ((desiredLang === 'zh' || desiredLang === 'en') && desiredLang !== state.lang) {
      state.lang = desiredLang;
      applyI18n();
    }
  }
  const userKey = status.user?.id || '__authed__';
  if (!window.location.hash && state.landingAppliedForUser !== userKey) {
    state.landingAppliedForUser = userKey;
    const preferredLanding =
      loadedSettings?.preferences?.landing_view ||
      loadedSettings?.org_defaults?.default_landing_view ||
      (status.personal ? 'today' : '');
    if (preferredLanding && VALID_VIEWS.includes(preferredLanding)) {
      switchView(preferredLanding, false);
    } else if (state.activeView === 'today') {
      personalDesk.open();
    }
  } else if (state.activeView === 'today') {
    personalDesk.open();
  } else if (state.activeView === 'settings') {
    settingsCenter?.open?.();
  }
  connectWorkspaceWebSocket();
  await refreshAllData();
  settingsCenter?.checkFirstRun?.();
}

function bootstrap() {
  personalDesk = createPersonalDesk({
    api: apiRequest,
    language: () => state.lang,
    actor: () => state.auth.user?.id,
    isActive: () => state.activeView === 'today' && state.auth.authenticated,
    notify: showToast,
    openSettings,
    onNotifyPermissionChange: () => {
      state.desktopNotificationsEnabled =
        'Notification' in window && window.Notification.permission === 'granted';
      if (state.desktopNotificationsEnabled) {
        window.localStorage.setItem(NOTIFY_STORAGE_KEY, '1');
      }
      renderNotifyToggle();
    },
    onWorkspaceSideEffect: (actionKind) => {
      if (actionKind === 'save_doc') loadDocs();
      else if (actionKind === 'create_mail_draft') loadMail();
      else if (actionKind === 'create_kanban_task') loadTasks();
      else if (actionKind === 'create_calendar_event') loadCalendarEvents();
      else if (actionKind === 'post_channel_message') loadMessages({ reset: true });
      scheduleNotificationsRefresh();
    },
  });
  settingsCenter = createSettingsCenter({
    api: apiRequest,
    language: () => state.lang,
    setLanguage: (lang, persistLocal = false) => {
      if (lang !== 'zh' && lang !== 'en') return;
      state.lang = lang;
      if (persistLocal) {
        window.localStorage.setItem('workdeck-lang', lang);
      } else {
        window.localStorage.removeItem('workdeck-lang');
      }
      applyI18n();
    },
    notify: showToast,
    openView: (viewId) => switchView(viewId),
    openTotpDialog,
    verifyAdminAuditChain,
    exportAuditJsonl,
    getServerVersion: () => ({
      version: state.serverVersion,
      meta: state.serverVersionMeta,
    }),
    onSettingsSaved: (updatedSettings) => {
      personalDesk?.syncSettings?.(updatedSettings);
    },
    onDesktopNotificationsChange: async (enabled) => {
      if (!enabled) {
        state.desktopNotificationsEnabled = false;
        window.localStorage.setItem(NOTIFY_STORAGE_KEY, '0');
        renderNotifyToggle();
        return;
      }
      if (!('Notification' in window)) return;
      let perm = window.Notification.permission;
      if (perm === 'default') {
        try {
          perm = await window.Notification.requestPermission();
        } catch {
          perm = 'denied';
        }
      }
      state.desktopNotificationsEnabled = perm === 'granted';
      window.localStorage.setItem(NOTIFY_STORAGE_KEY, state.desktopNotificationsEnabled ? '1' : '0');
      renderNotifyToggle();
    },
    onDialogClose: flushDeferredToasts,
    anyModalOpen: anyModalDialogOpen,
    isActive: () => state.activeView === 'settings' && state.auth.authenticated,
    actor: () => state.auth.user?.id,
  });
  const settingsRefreshBtn = byId('settings-refresh-btn');
  if (settingsRefreshBtn) {
    settingsRefreshBtn.addEventListener('click', () => settingsCenter?.open?.());
  }
  initThemeSwitcher();
  initLanguageToggle();
  initDesktopNotifications();
  initNotificationsCenter();
  initNavigation();
  initAuthHandlers();
  initTotpHandlers();
  initSearchDialog();
  initShortcutsDialog();
  initDialogLightDismissFallback();
  initPwaAndOfflineBanner();
  initConsentDialog();
  initMessengerHandlers();
  initMailHandlers();
  initDocsHandlers();
  initDriveHandlers();
  initTasksHandlers();
  initApprovalsHandlers();
  initCalendarAndMeetingHandlers();
  initPanelsHandlers();
  initCopilotAndSopsHandlers();
  initInfraHandlers();
  initDirectoryHandlers();

  byId('refresh-all-btn').addEventListener('click', async () => {
    await onAuthenticatedRefresh();
    showToast(state.lang === 'zh' ? '工作区数据已同步' : 'Workspace synchronized.', 'info');
  });

  byId('pending-approvals-jump').addEventListener('click', () => {
    if (state.consents.length > 0) {
      openConsentDialog(state.consents[0]);
    } else {
      selectApprovalTab('oa');
      switchView('approvals');
    }
  });

  window.addEventListener('beforeunload', () => {
    stopWirelessCast(false);
    leaveWebRtcMeeting(false);
    disconnectWorkspaceWebSocket();
    if (state.ws) {
      try {
        state.ws.close();
      } catch {
        // Ignore teardown error
      }
    }
  });

  applyI18n();
  redrawPanelCanvas();
  loadServerVersion();
  onAuthenticatedRefresh();
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', bootstrap);
} else {
  bootstrap();
}
