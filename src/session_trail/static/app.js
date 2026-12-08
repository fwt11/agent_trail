"use strict";

const SOURCE_LABELS = Object.freeze({
  "kimi-code": "Kimi Code",
  codebuddy: "CodeBuddy",
  "minimax-code": "MiniMax Code",
  zcode: "ZCode",
  "deepseek-harness": "DeepSeek Harness",
  pi: "Pi",
  opencode: "OpenCode",
  codex: "Codex",
  "claude-code": "Claude Code",
});
const t = (key, params) => window.I18N.t(key, params);

function tb(key) {
  const full = `backend.${key}`;
  const text = t(full);
  return text === full ? key : text;
}

const SOURCE_STATUS_KINDS = new Set(["ok", "unavailable", "experimental", "error", "incompatible"]);

// AionUI 式工具徽标：优先用各软件自己的 logo（内联 SVG，零外部资源）。
// openai / claude 路径来自 simple-icons（CC0）；zcode / kimi 等按其官方
// 图标形态定制（黑底圆角方块 + 粗白字母）；未收录的工具退回字母徽标。
const OPENAI_PATH = "M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z";
const CLAUDE_PATH = "m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z";

function svgGlyph(bg, path, scale) {
  const inner = path
    ? `<g transform="translate(4.56 4.56) scale(${scale ?? 0.62})" fill="#fff"><path d="${path}"/></g>`
    : "";
  return `<svg viewBox="0 0 24 24" aria-hidden="true"><rect width="24" height="24" rx="5.5" fill="${bg}"/>${inner}</svg>`;
}

function svgLetter(bg, letter, options = {}) {
  const shape = options.circle
    ? `<circle cx="12" cy="12" r="12" fill="${bg}"/>`
    : `<rect width="24" height="24" rx="5.5" fill="${bg}"/>`;
  const size = options.size ?? 12.5;
  const mono = options.mono ?? false;
  const family = mono ? "JetBrains Mono,Cascadia Mono,monospace" : "Noto Sans CJK SC,PingFang SC,sans-serif";
  const color = options.color ?? "#fff";
  const weight = options.weight ?? 700;
  return `<svg viewBox="0 0 24 24" aria-hidden="true">${shape}<text x="12" y="12.8" text-anchor="middle" dominant-baseline="central" font-family="${family}" font-size="${size}" font-weight="${weight}" fill="${color}">${letter}</text></svg>`;
}

const SOURCE_ICONS = Object.freeze({
  "kimi-code": svgLetter("#141414", "K", { circle: true }),
  zcode: svgLetter("#1c1c1e", "Z"),
  codex: svgGlyph("#0d0d0d", OPENAI_PATH),
  "claude-code": svgGlyph("#D97757", CLAUDE_PATH),
  "minimax-code": svgLetter("#2e7f74", "M"),
  codebuddy: svgLetter("#3f6fa5", "CB", { size: 10 }),
  opencode: svgLetter("#294c40", "&gt;_", { mono: true, size: 8 }),
  pi: svgLetter("#6d8a4e", "P"),
  "deepseek-harness": svgLetter("#4d6bfe", "DS", { size: 10 }),
});

const SOURCE_MARKS = Object.freeze({
  "kimi-code": { mark: "K", tone: "tone-plum" },
  zcode: { mark: "Z", tone: "tone-rust" },
  "minimax-code": { mark: "M", tone: "tone-teal" },
  codebuddy: { mark: "CB", tone: "tone-blue" },
  opencode: { mark: "OC", tone: "tone-forest" },
  codex: { mark: "CX", tone: "tone-slate" },
  "claude-code": { mark: "CC", tone: "tone-clay" },
  pi: { mark: "P", tone: "tone-moss" },
  "deepseek-harness": { mark: "DS", tone: "tone-ink" },
});

// 已落盘官方图标（static/logos/，经 /logos/<source> 白名单下发）：
// codebuddy/zcode 来自本机安装包，minimax/kimi/opencode 来自官网。
const FOLDER_SVG = '<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 4.5a1 1 0 0 1 1-1h3.2l1.5 1.8h6.3a1 1 0 0 1 1 1v6.2a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"/></svg>';

const SOURCE_LOGOS = Object.freeze(new Set([
  "codebuddy", "zcode", "minimax-code", "kimi-code", "opencode",
]));

function makeToolMark(source) {
  if (SOURCE_LOGOS.has(source)) {
    const node = element("span", "tool-mark tool-mark-logo");
    node.title = sourceLabel(source);
    const img = document.createElement("img");
    img.src = `/logos/${encodeURIComponent(source)}`;
    img.alt = "";
    node.append(img);
    return node;
  }
  const icon = SOURCE_ICONS[source];
  if (icon) {
    const node = element("span", "tool-mark tool-mark-svg");
    node.title = sourceLabel(source);
    node.innerHTML = icon;
    return node;
  }
  const conf = SOURCE_MARKS[source] || {
    mark: (sourceLabel(source)[0] || "?").toUpperCase(),
    tone: "tone-slate",
  };
  const node = element("span", `tool-mark ${conf.tone}`, conf.mark);
  node.title = sourceLabel(source);
  return node;
}

function statusLabel(kind) {
  return SOURCE_STATUS_KINDS.has(kind) ? t(`srcstatus.${kind}`) : kind;
}
const state = {
  period: "week",
  source: "",
  workdir: "",
  query: "",
  group: "",
  collapse: false,
  sessions: [],
  statuses: [],
  groups: [],
  activeSession: null,
  workbench: { content_enabled: true, chat_enabled: true, session_actions: false },
  // 渲染保状态（阶段 1）：上次渲染的会话集指纹 + 展开中的工作段（重建后回放）
  // null = 尚未渲染过（空数组的指纹是 ""，不能用空串当哨兵，否则 0 会话永远跳过首帧渲染）
  renderedFingerprint: null,
  expandedSegments: new Set(),
};
let apiKey = "";
let requestSequence = 0;
let searchTimer = null;
let toastTimer = null;

function localDay(value) {
  const date = new Date(value);
  const pad = (number) => String(number).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

function groupWorkSegments(sessions, gapMinutes = 45) {
  const sorted = [...sessions].sort(
    (left, right) => new Date(right.updated_at) - new Date(left.updated_at),
  );
  const groups = [];
  for (const session of sorted) {
    const timestamp = new Date(session.updated_at).getTime();
    const day = localDay(session.updated_at);
    const previous = groups.at(-1);
    const previousSession = previous?.sessions.at(-1);
    const previousTimestamp = previousSession
      ? new Date(previousSession.updated_at).getTime()
      : NaN;
    const gap = previousTimestamp - timestamp;
    if (
      previous &&
      previous.day === day &&
      previous.source === session.source &&
      previous.workdir === session.workdir_normalized &&
      Number.isFinite(timestamp) &&
      gap >= 0 &&
      gap <= gapMinutes * 60_000
    ) {
      previous.sessions.push(session);
    } else {
      groups.push({
        key: `${session.source}:${session.session_id}:${day}`,
        day,
        source: session.source,
        workdir: session.workdir_normalized,
        sessions: [session],
      });
    }
  }
  return groups;
}

function sourceLabel(source) {
  return SOURCE_LABELS[source] || source;
}

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function formatTime(value) {
  return new Intl.DateTimeFormat(I18N.locale, {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  }).format(new Date(value));
}

function formatFullTime(value) {
  if (!value) return t("common.unknown");
  return new Intl.DateTimeFormat(I18N.locale, {
    year: "numeric",
    month: "long",
    day: "numeric",
    weekday: "short",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  }).format(new Date(value));
}

function dateHeading(day) {
  const today = localDay(new Date());
  const yesterdayDate = new Date();
  yesterdayDate.setDate(yesterdayDate.getDate() - 1);
  const yesterday = localDay(yesterdayDate);
  const date = new Date(`${day}T00:00:00`);
  const formatted = new Intl.DateTimeFormat(I18N.locale, {
    month: "long",
    day: "numeric",
  }).format(date);
  const weekday = new Intl.DateTimeFormat(I18N.locale, { weekday: "long" }).format(date);
  const prefix = day === today ? t("date.today") : day === yesterday ? t("date.yesterday") : formatted;
  return { title: prefix, subtitle: day === today || day === yesterday ? `${formatted} · ${weekday}` : weekday };
}

function sessionTitle(session) {
  return session.title || t("session.unnamed");
}

function appendStats(parent, session) {
  const stats = element("span", "change-stats");
  if (session.additions === null && session.deletions === null && session.files_changed === null) {
    stats.textContent = t("stats.unknown");
  } else {
    if (session.additions !== null) {
      stats.append(element("span", "additions", `+${session.additions} `));
    }
    if (session.deletions !== null) {
      stats.append(element("span", "deletions", `−${session.deletions} `));
    }
    if (session.files_changed !== null) {
      stats.append(document.createTextNode(t("stats.files", { n: session.files_changed })));
    }
  }
  parent.append(stats);
}

async function api(path, options = {}) {
  const response = await fetch(path, {
    ...options,
    headers: {
      "X-Session-Trail-Key": apiKey,
      ...(options.body ? { "Content-Type": "application/json" } : {}),
      ...options.headers,
    },
  });
  if (!response.ok) {
    const error = new Error(`HTTP ${response.status}`);
    error.status = response.status;
    try {
      error.payload = await response.json();
    } catch {
      error.payload = null;
    }
    // 错误码化（阶段 1）：有稳定错误码且词典有译文时替换 message——
    // 现有 tb(message) 调用点零改动即可显示本地化文案（查不到码时维持原文回退）
    const code = error.payload?.code;
    if (code) {
      const key = `errcode.${code}`;
      const translated = t(key);
      if (translated && translated !== key) error.payload.message = translated;
    }
    throw error;
  }
  return response.json();
}

function periodRange(period) {
  if (period === "all") return {};
  const start = new Date();
  start.setHours(0, 0, 0, 0);
  const end = new Date(start);
  end.setDate(end.getDate() + 1);
  if (period === "yesterday") {
    start.setDate(start.getDate() - 1);
    end.setDate(end.getDate() - 1);
  } else if (period === "week") {
    start.setDate(start.getDate() - 6);
  }
  return { since: start.toISOString(), until: end.toISOString() };
}

async function loadTimeline({ quiet = false } = {}) {
  const sequence = ++requestSequence;
  if (!quiet) {
    document.getElementById("loading").hidden = false;
    document.getElementById("empty").hidden = true;
  }
  const params = new URLSearchParams({ limit: "1000", ...periodRange(state.period) });
  if (state.source) params.set("source", state.source);
  if (state.workdir) params.set("workdir", state.workdir);
  if (state.query) params.set("query", state.query);
  if (state.group) params.set("group", state.group);
  try {
    const result = await api(`/api/sessions?${params}`);
    if (sequence !== requestSequence) return;
    state.sessions = result.sessions;
    document.getElementById("error-banner").hidden = true;
    // 指纹未变则跳过全量重建（30s 心跳多数是白重建，还会摧毁展开的工作段与打开中的菜单）
    const fingerprint = timelineFingerprint(state.sessions);
    if (state.renderedFingerprint !== null && fingerprint === state.renderedFingerprint) {
      // 数据未变：跳过重建，但恢复空态可见性（函数开头把 empty 藏了配合 loading）
      document.getElementById("empty").hidden = state.sessions.length !== 0;
      return;
    }
    state.renderedFingerprint = fingerprint;
    renderTimeline();
  } catch (error) {
    if (sequence !== requestSequence) return;
    showError(t("error.load_failed"));
  } finally {
    if (sequence === requestSequence) document.getElementById("loading").hidden = true;
  }
}

// ---- 技能统一管理（矩阵视图）----

async function loadSkills() {
  const loading = document.getElementById("skills-loading");
  const table = document.getElementById("skills-table");
  if (!table) return;
  loading.hidden = false;
  let result;
  try {
    result = await api("/api/skills");
  } catch (error) {
    loading.hidden = true;
    table.replaceChildren(element("p", "skills-empty", t("skills.load_failed")));
    return;
  }
  loading.hidden = true;
  document.getElementById("skills-hub").textContent = `${t("skills.hub")}: ${result.hub}`;
  document.getElementById("skills-count").textContent = result.skills.length;
  table.replaceChildren();
  table.style.setProperty(
    "--skill-agent-cols",
    `repeat(${Math.max(result.agents.length, 1)}, minmax(96px, 110px))`,
  );
  const header = element("div", "skills-row skills-head");
  header.append(element("span", "skills-cell skill-name", t("skills.skill")));
  for (const agent of result.agents) header.append(element("span", "skills-cell skill-agent", agent.label));
  header.append(element("span", "skills-cell skill-actions", ""));
  table.append(header);
  const refresh = (updated) => renderSkillsTable(updated.skills, result.agents);
  for (const skill of result.skills) table.append(buildSkillRow(skill, result.agents, refresh));
}

// 矩阵单行构建：loadSkills 首次渲染与 install/remove 成功后的局部刷新共用，
// refresh 为空时输出纯静态行（无安装/移除按钮）。
function buildSkillRow(skill, agents, refresh) {
  const row = element("div", "skills-row");
  const nameCell = element("button", "skills-cell skill-name skill-expand");
  nameCell.type = "button";
  nameCell.title = skill.description || skill.id;
  nameCell.addEventListener("click", () => openSkillPanel(skill));
  nameCell.append(
    element("span", "", skill.name),
    skill.in_hub ? element("span", "skill-hub-tag", t("skills.in_hub")) : element("span", "skill-hub-tag is-loose", t("skills.no_hub")),
  );
  row.append(nameCell);
  for (const agent of agents) {
    const presence = skill.present[agent.source];
    const cell = element("span", `skills-cell skill-presence ${presence ? (presence.kind === "symlink" ? "is-symlink" : "is-entity") : "is-missing"}`);
    if (presence) {
      cell.textContent = presence.kind === "symlink" ? "⇄" : "●";
      cell.title = presence.kind === "symlink" ? t("skills.symlink") : t("skills.entity");
    } else {
      cell.textContent = "—";
      if (refresh) {
        const install = element("button", "text-button skill-install", t("skills.install"));
        install.type = "button";
        install.addEventListener("click", async (event) => {
          event.stopPropagation();
          if (!skill.hub_path) {
            showToast(t("skills.no_hub_path"));
            return;
          }
          install.disabled = true;
          try {
            const updated = await api("/api/skills/install", {
              method: "POST",
              body: JSON.stringify({ skill_path: skill.hub_path, agents: [agent.source] }),
            });
            showToast(t("skills.installed"));
            refresh(updated);
          } catch (err) {
            install.disabled = false;
            showToast(t("skills.failed"));
          }
        });
        cell.append(install);
      }
    }
    row.append(cell);
  }
  const actions = element("span", "skills-cell skill-actions");
  const linked = Object.entries(skill.present).filter(([, v]) => v.kind === "symlink").map(([k]) => k);
  if (linked.length && refresh) {
    const removeBtn = element("button", "text-button skill-remove", t("skills.remove"));
    removeBtn.type = "button";
    removeBtn.addEventListener("click", async () => {
      removeBtn.disabled = true;
      try {
        const updated = await api("/api/skills/remove", {
          method: "POST",
          body: JSON.stringify({ skill_name: skill.id, agents: linked }),
        });
        showToast(t("skills.removed"));
        refresh(updated);
      } catch (err) {
        removeBtn.disabled = false;
        showToast(t("skills.failed"));
      }
    });
    actions.append(removeBtn);
  }
  row.append(actions);
  return row;
}

// 技能详情对话框：行内数据先填，正文异步拉（/api/skills/detail 为桌面版后端专属，
// 拉取失败时仅展示元信息与安装位置，双版本不破）
// 技能详情面板：行内数据先填，正文异步拉（/api/skills/detail 为桌面版后端专属，
// 拉取失败时仅展示元信息与安装位置，双版本不破）
function openSkillPanel(skill) {
  const content = document.getElementById("skill-detail-content");
  const empty = document.getElementById("skill-detail-empty");
  if (!content || !empty) return;
  empty.hidden = true;
  content.hidden = false;
  const title = document.getElementById("skill-detail-title");
  title.replaceChildren(
    element("span", "", skill.name || skill.id),
    skill.in_hub ? element("span", "skill-hub-tag", t("skills.in_hub")) : element("span", "skill-hub-tag is-loose", t("skills.no_hub")),
  );
  document.getElementById("skill-detail-desc").textContent = skill.description || "";
  const paths = document.getElementById("skill-detail-paths");
  paths.replaceChildren();
  const pathRow = (label, kind, path) => {
    const row = element("div", "skill-path-row");
    row.append(
      element("span", "skill-path-agent", label),
      element("span", "skill-path-kind", kind === "symlink" ? t("skills.symlink") : t("skills.entity")),
      element("code", "skill-path-value", path || ""),
    );
    return row;
  };
  if (skill.hub_path) paths.append(pathRow(t("skills.hub_label"), "entity", skill.hub_path));
  for (const [source, presence] of Object.entries(skill.present || {})) {
    paths.append(pathRow(sourceLabel(source), presence.kind, presence.path));
  }
  const body = document.getElementById("skill-detail-body");
  const status = document.getElementById("skill-detail-body-status");
  body.replaceChildren();
  status.hidden = false;
  status.textContent = t("messages.loading");
  api(`/api/skills/detail?id=${encodeURIComponent(skill.id)}`)
    .then((detail) => {
      body.innerHTML = markdownToHtml(detail.body || "");
      if (!detail.body) status.textContent = t("skills.body_empty");
      else status.hidden = true;
    })
    .catch(() => {
      status.textContent = t("skills.detail_unavailable");
    });
}

function renderSkillsTable(skills, agents) {
  document.getElementById("skills-count").textContent = skills.length;
  const table = document.getElementById("skills-table");
  table.style.setProperty(
    "--skill-agent-cols",
    `repeat(${Math.max(agents.length, 1)}, minmax(96px, 110px))`,
  );
  const rows = skills.map((skill) => buildSkillRow(skill, agents, (updated) => renderSkillsTable(updated.skills, agents)));
  const head = table.querySelector(".skills-head");
  table.replaceChildren(...(head ? [head, ...rows] : rows));
}

async function fetchUpdateBadge() {
  const badge = document.getElementById("update-badge");
  if (!badge) return;
  let result;
  try {
    result = await api("/api/update/status");
    // 缓存超过一天（托盘没跑或检查失败）：自动强制刷新一次。
    if ((result.cache_age ?? 0) > 86_400 || (!result.has_update && !result.checked_at)) {
      result = await api("/api/update/check", { method: "POST" });
    }
  } catch (error) {
    return;
  }
  if (result.has_update && result.latest) {
    badge.textContent = `↑ ${result.latest}`;
    badge.title = t("update.badge_hint", { current: result.current || "?" });
    badge.hidden = false;
  } else {
    badge.hidden = true;
  }
}

async function loadFilterOptions() {
  const result = await api("/api/sessions?limit=1000");
  const sourceSelect = document.getElementById("source-filter");
  const projectSelect = document.getElementById("project-filter");
  const currentProject = projectSelect.value;
  const sources = new Set(result.sessions.map((session) => session.source));
  for (const status of state.statuses) sources.add(status.source);
  sourceSelect.replaceChildren(new Option(t("filter.all_tools"), ""));
  for (const source of [...sources].sort()) {
    sourceSelect.add(new Option(sourceLabel(source), source));
  }
  sourceSelect.value = state.source;
  const projects = new Map();
  for (const session of result.sessions) {
    if (!projects.has(session.workdir_normalized)) {
      projects.set(session.workdir_normalized, session.workdir);
    }
  }
  projectSelect.replaceChildren(new Option(t("filter.all_projects"), ""));
  for (const [normalized, workdir] of [...projects].sort((left, right) => left[1].localeCompare(right[1]))) {
    const option = new Option(workdir, normalized);
    option.title = workdir;
    projectSelect.add(option);
  }
  projectSelect.value = currentProject;
}

// 分组过滤下拉 + state.groups（Python 版后端无此端点：失败时静默，页面保持原样）
async function loadGroups() {
  if (!document.getElementById("group-filter")) return;
  let result;
  try {
    result = await api("/api/sessions/groups");
  } catch (error) {
    return;
  }
  state.groups = result.groups || [];
  const select = document.getElementById("group-filter");
  select.replaceChildren(
    new Option(t("filter.all_groups"), ""),
    new Option(t("filter.ungrouped"), "none"),
  );
  for (const group of state.groups) {
    select.add(new Option(`${group.name} (${group.count})`, group.id));
  }
  select.value = state.group;
  if (select.value !== state.group) state.group = "";
}

// 侧栏「已隐藏会话」：列出隐藏集并支持一键恢复（session_actions 能力；跨时间范围全量列出）
async function loadHiddenSessions() {
  const panel = document.getElementById("hidden-panel");
  if (!panel || !state.workbench.session_actions) return;
  let result;
  try {
    result = await api("/api/sessions?hidden=true&limit=1000");
  } catch (error) {
    return;
  }
  const sessions = result.sessions || [];
  const count = document.getElementById("hidden-count");
  count.textContent = sessions.length ? String(sessions.length) : "";
  const empty = document.getElementById("hidden-empty");
  const list = document.getElementById("hidden-list");
  list.replaceChildren();
  empty.hidden = sessions.length !== 0;
  for (const session of sessions) {
    const row = element("div", "hidden-row");
    const main = element("button", "hidden-main");
    main.type = "button";
    main.title = session.workdir || "";
    main.append(
      element("span", "hidden-title", sessionTitle(session)),
      element("span", "hidden-meta", `${sourceLabel(session.source)} · ${formatTime(session.updated_at)}`),
    );
    main.addEventListener("click", () => showDetails(session));
    const restore = element("button", "text-button hidden-restore", t("hidden.restore"));
    restore.type = "button";
    restore.addEventListener("click", async () => {
      restore.disabled = true;
      try {
        await api("/api/sessions/hide", {
          method: "POST",
          body: JSON.stringify({ source: session.source, session_id: session.session_id, hidden: false }),
        });
        showToast(t("toast.session_restored"));
        await Promise.all([loadTimeline({ quiet: true }), loadHiddenSessions()]);
        loadFilterOptions().catch(() => {});
        loadGroups();
      } catch (error) {
        restore.disabled = false;
        showToast(t("toast.session_restore_failed"));
      }
    });
    row.append(main, restore);
    list.append(row);
  }
}

async function loadStatus() {
  const status = await api("/api/status");
  state.statuses = status.sources;
  state.workbench = {
    content_enabled: Boolean(status.content_enabled),
    chat_enabled: Boolean(status.chat_enabled),
    session_actions: Boolean(status.session_actions),
    thread_actions: Boolean(status.thread_actions),
  };
  loadGroups();
  loadHiddenSessions().catch(() => {});
  loadArchivedThreads().catch(() => {});
  const versionBadge = document.getElementById("brand-version");
  if (versionBadge && status.version) {
    versionBadge.textContent = `v${status.version}`;
    versionBadge.hidden = false;
  }
  fetchUpdateBadge();
  document.getElementById("last-scan").textContent = status.last_scanned_at
    ? t("status.scanned_at", { time: formatTime(status.last_scanned_at) })
    : t("status.not_scanned");
  const available = status.sources.filter((source) => source.kind === "ok").length;
  document.getElementById("source-summary").textContent = t("sources.available", { n: available });
  const list = document.getElementById("source-list");
  list.replaceChildren();
  for (const source of status.sources) {
    const row = element("div", "source-status");
    row.append(
      element("span", "", sourceLabel(source.source)),
      element("span", "source-state", statusLabel(source.kind)),
    );
    if (source.error_count) {
      row.append(element("span", "source-error", t("sources.skipped", { n: source.error_count })));
    }
    list.append(row);
  }
}

function makeSourceBadge(source) {
  const badge = element("span", "source-badge", sourceLabel(source));
  badge.dataset.source = source;
  return badge;
}

function sessionGroupOf(session) {
  return state.groups.find((group) => group.id === session.group_id) || null;
}

function makeSessionButton(session, child = false) {
  const button = element("button", "session-main");
  button.type = "button";
  button.dataset.sessionId = session.session_id;
  button.setAttribute("aria-label", t("card.aria_view", { source: sourceLabel(session.source), workdir: session.workdir }));
  const meta = element("span", "session-meta");
  if (child) {
    meta.append(element("span", "child-time", formatTime(session.updated_at)));
  } else {
    meta.append(makeSourceBadge(session.source));
  }
  const group = sessionGroupOf(session);
  if (group) meta.append(element("span", "group-badge", group.name));
  if (session.source_missing) meta.append(element("span", "missing-badge", t("badge.missing")));
  button.append(
    meta,
    element("span", "session-title", sessionTitle(session)),
    element("span", "session-path", session.workdir),
  );
  const footer = element("span", "session-footer");
  appendStats(footer, session);
  if (!child) footer.append(element("span", "open-hint", t("card.open_hint")));
  button.append(footer);
  button.addEventListener("click", () => showDetails(session));
  return button;
}

// 卡片动作菜单（⋯）：重命名 / 移动到分组 / 隐藏。仅 session_actions 能力开启时渲染
// （Rust 后端专属能力；Python 版无此端点，前端自动退化为无动作按钮）
function attachSessionActions(container, session) {
  if (!state.workbench.session_actions) return;
  const more = element("button", "session-more");
  more.type = "button";
  more.textContent = "⋯";
  more.title = t("session.actions");
  more.setAttribute("aria-label", t("session.actions"));
  more.setAttribute("aria-haspopup", "menu");
  more.setAttribute("aria-expanded", "false");
  more.addEventListener("click", (event) => {
    event.stopPropagation();
    const menu = container.querySelector(".session-action-menu");
    if (!menu) return;
    const wasHidden = menu.hidden;
    for (const other of document.querySelectorAll(".session-action-menu")) other.hidden = true;
    menu.hidden = !wasHidden;
    more.setAttribute("aria-expanded", String(!menu.hidden));
  });
  const menu = element("div", "session-action-menu");
  menu.setAttribute("role", "menu");
  menu.hidden = true;
  const item = (label, handler) => {
    const button = element("button", "session-action-item", label);
    button.type = "button";
    button.addEventListener("click", (event) => {
      event.stopPropagation();
      menu.hidden = true;
      handler();
    });
    menu.append(button);
  };
  item(t("session.rename"), () => openSessionRename(session));
  item(t("session.group_move"), () => openSessionGroupDialog(session));
  item(t("session.hide"), () => hideSession(session));
  container.append(more, menu);
}

// 归档 = 软隐藏（chat_threads.hidden=1）：从线程列表消失，可在侧栏「已归档」分组找回
async function archiveThread(thread) {
  try {
    await api("/api/chat/threads/hide", {
      method: "POST",
      body: JSON.stringify({ thread_id: thread.id, hidden: true }),
    });
    showToast(t("toast.thread_archived"));
    if (chatState.activeThreadId === thread.id) setChatMode("start");
    await Promise.all([loadChatThreads(), loadArchivedThreads()]);
  } catch (error) {
    showToast(t("toast.thread_archive_failed"));
  }
}

async function deleteThread(thread) {
  if (!(await confirmDialog(t("chat.thread_delete_confirm", { title: thread.title || t("chat.title") })))) return;
  try {
    await api("/api/chat/threads/delete", {
      method: "POST",
      body: JSON.stringify({ thread_id: thread.id }),
    });
    showToast(t("toast.thread_deleted"));
    if (chatState.activeThreadId === thread.id) setChatMode("start");
    await Promise.all([loadChatThreads(), loadArchivedThreads()]);
  } catch (error) {
    showToast(t("toast.thread_delete_failed"));
  }
}

// 侧栏「已归档」分组：列出归档线程并支持取消归档（thread_actions 能力）
async function loadArchivedThreads() {
  const panel = document.getElementById("thread-archive-panel");
  if (!panel) return;
  if (!state.workbench.thread_actions) {
    panel.hidden = true;
    return;
  }
  let result = { threads: [] };
  try {
    result = await api("/api/chat/threads?hidden=true");
  } catch (error) {
    return;
  }
  const threads = result.threads || [];
  panel.hidden = false;
  document.getElementById("thread-archive-count").textContent =
    threads.length ? String(threads.length) : "";
  const empty = document.getElementById("thread-archive-empty");
  const list = document.getElementById("thread-archive-list");
  list.replaceChildren();
  empty.hidden = threads.length !== 0;
  for (const thread of threads) {
    const row = element("div", "hidden-row");
    const main = element("button", "hidden-main");
    main.type = "button";
    main.title = thread.workdir || "";
    main.append(
      element("span", "hidden-title", thread.title || t("chat.title")),
      element("span", "hidden-meta", `${sourceLabel(thread.source)} · ${formatTime(thread.updated_at)}`),
    );
    main.addEventListener("click", () => selectThread(thread.id).catch(() => {}));
    const restore = element("button", "text-button hidden-restore", t("chat.thread_unarchive"));
    restore.type = "button";
    restore.addEventListener("click", async () => {
      restore.disabled = true;
      try {
        await api("/api/chat/threads/hide", {
          method: "POST",
          body: JSON.stringify({ thread_id: thread.id, hidden: false }),
        });
        showToast(t("toast.thread_unarchived"));
        await Promise.all([loadChatThreads(), loadArchivedThreads()]);
      } catch (error) {
        restore.disabled = false;
        showToast(t("toast.thread_unarchive_failed"));
      }
    });
    row.append(main, restore);
    list.append(row);
  }
}

async function hideSession(session) {
  if (!(await confirmDialog(t("session.hide_confirm", { title: sessionTitle(session) })))) return;
  try {
    await api("/api/sessions/hide", {
      method: "POST",
      body: JSON.stringify({ source: session.source, session_id: session.session_id, hidden: true }),
    });
    showToast(t("toast.session_hidden"));
    state.sessions = state.sessions.filter(
      (item) => !(item.source === session.source && item.session_id === session.session_id),
    );
    renderTimeline();
    loadFilterOptions().catch(() => {});
    loadGroups();
    loadHiddenSessions().catch(() => {});
  } catch (error) {
    showToast(t("toast.session_hide_failed"));
  }
}

// ---- 会话重命名 / 分组（session_actions 能力）----

function updateSessionInState(updated) {
  const index = state.sessions.findIndex(
    (item) => item.source === updated.source && item.session_id === updated.session_id,
  );
  if (index >= 0) state.sessions[index] = updated;
  if (
    state.activeSession &&
    state.activeSession.source === updated.source &&
    state.activeSession.session_id === updated.session_id
  ) {
    state.activeSession = updated;
  }
}

function openSessionRename(session) {
  state.activeSession = session;
  const input = document.getElementById("session-rename-input");
  input.value = sessionTitle(session);
  document.getElementById("session-rename-dialog").showModal();
  input.focus();
  input.select();
}

async function applySessionRename() {
  const session = state.activeSession;
  const input = document.getElementById("session-rename-input");
  const title = input.value.trim();
  if (!session || !title) return;
  try {
    const result = await api("/api/sessions/rename", {
      method: "POST",
      body: JSON.stringify({ source: session.source, session_id: session.session_id, title }),
    });
    if (result.session) updateSessionInState(result.session);
    // 详情对话框开着时同步标题；没开则只刷时间线
    if (document.getElementById("session-dialog").open) {
      document.getElementById("detail-title").textContent = sessionTitle(state.activeSession);
    }
    document.getElementById("session-rename-dialog").close();
    renderTimeline();
    showToast(t("toast.session_renamed"));
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("toast.session_rename_failed"));
  }
}

function openSessionGroupDialog(session) {
  state.activeSession = session;
  renderSessionGroupList();
  document.getElementById("session-group-new-name").value = "";
  document.getElementById("session-group-dialog").showModal();
}

function renderSessionGroupList() {
  const session = state.activeSession;
  const list = document.getElementById("session-group-list");
  list.replaceChildren();
  const rowFor = (value, label, checked) => {
    const row = element("label", "session-group-row");
    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = "session-group-choice";
    radio.value = value;
    radio.checked = checked;
    const name = element("span", "session-group-name", label);
    row.append(radio, name);
    return { row, name };
  };
  const current = session?.group_id || "";
  list.append(rowFor("", t("session.group_none"), current === "").row);
  for (const group of state.groups) {
    const entry = rowFor(group.id, `${group.name} (${group.count})`, current === group.id);
    const renameButton = element("button", "text-button session-group-manage", t("session.group_rename"));
    renameButton.type = "button";
    renameButton.addEventListener("click", (event) => {
      event.preventDefault();
      renameGroupInline(entry.name, group);
    });
    const deleteButton = element("button", "text-button session-group-manage is-danger", t("session.group_delete"));
    deleteButton.type = "button";
    deleteButton.addEventListener("click", async (event) => {
      event.preventDefault();
      if (!(await confirmDialog(t("session.group_delete_confirm", { name: group.name })))) return;
      try {
        await api("/api/sessions/groups/delete", {
          method: "POST",
          body: JSON.stringify({ group_id: group.id }),
        });
        if (state.group === group.id) state.group = "";
        await loadGroups();
        renderSessionGroupList();
        renderTimeline();
        loadFilterOptions().catch(() => {});
        showToast(t("toast.group_deleted"));
      } catch (error) {
        showToast(t("toast.group_delete_failed"));
      }
    });
    entry.row.append(renameButton, deleteButton);
    list.append(entry.row);
  }
}

function renameGroupInline(nameSpan, group) {
  const input = document.createElement("input");
  input.type = "text";
  input.maxLength = 60;
  input.value = group.name;
  input.className = "session-group-rename-input";
  nameSpan.replaceChildren(input);
  input.focus();
  input.select();
  const commit = async () => {
    const name = input.value.trim();
    if (!name || name === group.name) {
      renderSessionGroupList();
      return;
    }
    try {
      await api("/api/sessions/groups/rename", {
        method: "POST",
        body: JSON.stringify({ group_id: group.id, name }),
      });
      await loadGroups();
      renderSessionGroupList();
      renderTimeline();
      showToast(t("toast.group_renamed"));
    } catch (error) {
      showToast(error.payload?.message ? tb(error.payload.message) : t("toast.group_rename_failed"));
      renderSessionGroupList();
    }
  };
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      commit();
    } else if (event.key === "Escape") {
      renderSessionGroupList();
    }
  });
  input.addEventListener("blur", commit);
}

async function createGroupAndAssign() {
  const session = state.activeSession;
  const input = document.getElementById("session-group-new-name");
  const name = input.value.trim();
  if (!session || !name) return;
  try {
    const created = await api("/api/sessions/groups/create", {
      method: "POST",
      body: JSON.stringify({ name }),
    });
    input.value = "";
    await loadGroups();
    renderSessionGroupList();
    const radio = document.querySelector(
      `#session-group-list input[value="${CSS.escape(created.group.id)}"]`,
    );
    if (radio) radio.checked = true;
    showToast(t("toast.group_created"));
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("toast.group_create_failed"));
  }
}

async function applySessionGroup() {
  const session = state.activeSession;
  if (!session) return;
  const radio = document.querySelector(
    '#session-group-list input[name="session-group-choice"]:checked',
  );
  if (!radio) return;
  const groupId = radio.value || null;
  try {
    const result = await api("/api/sessions/assign-group", {
      method: "POST",
      body: JSON.stringify({ source: session.source, session_id: session.session_id, group_id: groupId }),
    });
    if (result.session) updateSessionInState(result.session);
    document.getElementById("session-group-dialog").close();
    renderTimeline();
    loadGroups();
    showToast(t("toast.session_grouped"));
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("toast.session_group_failed"));
  }
}

// 渲染指纹：只取影响时间线呈现的字段。任何一条会话的标题/分组/时间/集合变化都会改变指纹。
function timelineFingerprint(sessions) {
  return sessions
    .map((s) => `${s.source}:${s.session_id}:${s.updated_at}:${s.title ?? ""}:${s.group_id ?? ""}`)
    .join("|");
}

function makeSegment(group) {
  const latest = group.sessions[0];
  const entry = element("article", "session-entry");
  entry.dataset.source = group.source;
  entry.dataset.sessionId = latest.session_id;
  const time = element("time", "time-rail", formatTime(latest.updated_at));
  time.dateTime = latest.updated_at;
  const card = element("div", "session-card");
  entry.append(time, card);
  if (group.sessions.length === 1) {
    card.append(makeSessionButton(latest));
    attachSessionActions(card, latest);
    return entry;
  }
  const toggle = element("button", "session-main segment-toggle");
  toggle.type = "button";
  toggle.setAttribute("aria-expanded", "false");
  const meta = element("span", "session-meta");
  meta.append(makeSourceBadge(group.source), element("span", "segment-badge", t("segment.badge", { n: group.sessions.length })));
  const footer = element("span", "session-footer");
  footer.append(
    element("span", "", `${formatTime(group.sessions.at(-1).updated_at)} — ${formatTime(latest.updated_at)}`),
    element("span", "open-hint", t("segment.expand")),
  );
  toggle.append(
    meta,
    element("span", "session-title", sessionTitle(latest)),
    element("span", "session-path", latest.workdir),
    footer,
  );
  const children = element("div", "segment-children");
  children.hidden = true;
  for (const session of group.sessions) {
    const wrap = element("div", "session-child-wrap");
    wrap.append(makeSessionButton(session, true));
    attachSessionActions(wrap, session);
    children.append(wrap);
  }
  const segmentKey = `${group.source}:${latest.session_id}`;
  if (state.expandedSegments.has(segmentKey)) {
    children.hidden = false;
    toggle.setAttribute("aria-expanded", "true");
  }
  toggle.addEventListener("click", () => {
    children.hidden = !children.hidden;
    if (children.hidden) state.expandedSegments.delete(segmentKey);
    else state.expandedSegments.add(segmentKey);
    toggle.setAttribute("aria-expanded", String(!children.hidden));
  });
  card.append(toggle, children);
  return entry;
}


// 首次运行引导（阶段 3）：0 会话 + 「全部」时间段时展示各 Agent 检测状态与隐私说明
function renderOnboarding() {
  const nodes = [
    element("span", "empty-mark", "∅"),
    element("h3", "", t("empty.title")),
    element("p", "", t("empty.text")),
    element("p", "onboard-heading", t("onboarding.heading")),
  ];
  const list = element("ul", "onboard-sources");
  for (const status of state.statuses) {
    const kind = status.kind || "unavailable";
    const detected = kind === "ok" || kind === "experimental";
    const dot = element(
      "span",
      `onboard-dot ${detected ? "is-ok" : kind === "error" ? "is-error" : "is-missing"}`,
      detected ? "●" : kind === "error" ? "!" : "—",
    );
    const item = element("li", "onboard-source");
    item.append(
      dot,
      element("span", "onboard-name", sourceLabel(status.source)),
      element("span", "onboard-state", t(`onboarding.${detected ? "found" : kind === "error" ? "error" : kind === "incompatible" ? "incompatible" : "missing"}`)),
    );
    list.append(item);
  }
  nodes.push(list);
  nodes.push(element("p", "onboard-note", t("onboarding.privacy")));
  nodes.push(element("p", "onboard-note", t("filter.note")));
  return nodes;
}

function renderTimeline() {
  const timeline = document.getElementById("timeline");
  timeline.replaceChildren();
  const groups = state.collapse
    ? groupWorkSegments(state.sessions)
    : state.sessions.map((session) => ({ day: localDay(session.updated_at), sessions: [session], source: session.source }));
  document.getElementById("result-count").textContent = state.sessions.length;
  const emptyPanel = document.getElementById("empty");
  emptyPanel.hidden = state.sessions.length !== 0;
  // 首次运行引导：全部时间段也扫不到任何会话时，给出支持的 Agent 清单与隐私说明
  if (state.sessions.length === 0) {
    emptyPanel.replaceChildren(...renderOnboarding());
  }
  const days = new Map();
  for (const group of groups) {
    if (!days.has(group.day)) days.set(group.day, []);
    days.get(group.day).push(group);
  }
  for (const [day, dayGroups] of days) {
    const block = element("section", "date-block");
    const heading = element("header", "date-heading");
    const text = dateHeading(day);
    const time = element("time", "", text.title);
    time.dateTime = day;
    heading.append(time, element("span", "", text.subtitle));
    const items = element("div", "date-items");
    for (const group of dayGroups) items.append(makeSegment(group));
    block.append(heading, items);
    timeline.append(block);
  }
}

function showDetails(session, options = {}) {
  state.activeSession = session;
  session.__autoLoadMessages = Boolean(options.autoLoadMessages) || Boolean(session.__autoLoadMessages);
  const dialog = document.getElementById("session-dialog");
  const detailRename = document.getElementById("detail-rename");
  if (detailRename) detailRename.hidden = !state.workbench.session_actions;
  document.getElementById("detail-source").replaceChildren(makeSourceBadge(session.source));
  document.getElementById("detail-title").textContent = sessionTitle(session);
  document.getElementById("detail-workdir").textContent = session.workdir;
  document.getElementById("detail-id").textContent = session.session_id;
  document.getElementById("detail-created").textContent = formatFullTime(session.created_at);
  document.getElementById("detail-updated").textContent = formatFullTime(session.updated_at);
  const stats = document.getElementById("detail-stats");
  stats.replaceChildren();
  appendStats(stats, session);
  document.getElementById("detail-locator").textContent = session.source_locator || t("common.unknown");
  const warning = document.getElementById("detail-warning");
  warning.hidden = !session.source_missing;
  warning.textContent = session.source_missing ? t("resume.warning_missing") : "";
  const resume = document.getElementById("resume-button");
  const supported = session.resume_kind === "cli";
  resume.hidden = !supported;
  resume.disabled = !supported || session.source_missing || !session.workdir_exists || session.cli_available === false;
  const reason = document.getElementById("resume-reason");
  if (!supported) {
    reason.textContent = t("resume.reason_view_only");
  } else if (session.source_missing) {
    reason.textContent = t("resume.reason_missing");
  } else if (!session.workdir_exists) {
    reason.textContent = t("resume.reason_noworkdir");
  } else if (session.cli_available === false) {
    reason.textContent = t("resume.reason_no_cli");
  } else {
    reason.textContent = t("resume.reason_ok");
  }
  const handoff = document.getElementById("handoff-button");
  if (handoff) {
    handoff.hidden = !state.workbench.chat_enabled;
    handoff.onclick = () => openHandoffDialog(
      [{ source: session.source, session_id: session.session_id, title: session.title || "", updated_at: session.updated_at || "" }],
      session.workdir,
    );
  }
  resetDetailMessages(session);
  dialog.showModal();
  if (session.__autoLoadMessages) loadSessionMessages(session);
}

function setHandoffMode(mode) {
  const brief = document.getElementById("handoff-mode-brief");
  // 多来源时简报模式不可用（构建器是单会话的），防御性回落到视图
  if (mode === "brief" && brief && brief.disabled) mode = "view";
  chatState.handoffMode = mode;
  if (brief) brief.classList.toggle("is-active", mode === "brief");
  const view = document.getElementById("handoff-mode-view");
  if (view) view.classList.toggle("is-active", mode === "view");
  const desc = document.getElementById("handoff-desc");
  if (desc) desc.textContent = mode === "view" ? t("overlay.desc") : t("handoff.desc");
  const polish = document.querySelector(".handoff-polish");
  if (polish) polish.hidden = mode === "view";
  const hint = document.getElementById("handoff-multi-hint");
  if (hint) hint.hidden = !brief?.disabled;
}

function openHandoffDialog(sessions, workdir) {
  // sessions：选中的会话行（可跨来源，新→旧）。单来源时保留 sourceSession 供简报模式用。
  const list = Array.isArray(sessions) ? sessions : [];
  const first = list[0] || null;
  const multi = new Set(list.map((item) => item.source)).size > 1;
  chatState.handoffSource = {
    sessions: list,
    workdir: workdir || "",
    sourceSession: first && !multi ? `${first.source}:${first.session_id}` : null,
  };
  const brief = document.getElementById("handoff-mode-brief");
  if (brief) brief.disabled = multi; // 先置状态，setHandoffMode 依据它决定多来源提示
  setHandoffMode(multi ? "view" : "brief");
  const pills = document.getElementById("handoff-agents");
  pills.replaceChildren();
  const available = chatState.agents.filter((agent) => agent.available);
  if (!available.length) {
    pills.append(element("span", "pill-empty", t("chat.no_agent")));
  }
  for (const agent of available) {
    const pill = element("button", "agent-pill");
    pill.type = "button";
    pill.dataset.source = agent.source;
    pill.append(makeToolMark(agent.source), element("span", "", sourceLabel(agent.source)));
    pill.addEventListener("click", () => {
      for (const item of pills.querySelectorAll(".agent-pill")) {
        item.classList.toggle("is-active", item.dataset.source === agent.source);
      }
    });
    if (pill === pills.querySelector(".agent-pill")) pill.classList.add("is-active");
    pills.append(pill);
  }
  document.getElementById("handoff-dialog").showModal();
}

// 选中来源 → overlay 层：每来源先取最近会话保证都有代表，再轮转补较新会话（≤8 层，服务端上限）
function buildOverlayLayers(sessions) {
  const bySource = new Map();
  for (const item of sessions || []) {
    if (!bySource.has(item.source)) bySource.set(item.source, []);
    bySource.get(item.source).push(item);
  }
  const layers = [];
  let added = true;
  while (layers.length < 8 && added) {
    added = false;
    for (const list of bySource.values()) {
      const item = list.shift();
      if (!item) continue;
      layers.push({
        kind: "session",
        source: item.source,
        session_id: item.session_id,
        title: item.title || "",
        as_of: item.updated_at || "",
      });
      added = true;
      if (layers.length >= 8) break;
    }
  }
  return layers;
}

async function createHandoff() {
  const info = chatState.handoffSource;
  if (!info) return;
  const selected = document.querySelector("#handoff-agents .agent-pill.is-active");
  const target = selected ? selected.dataset.source : (chatState.agents.find((a) => a.available) || {}).source;
  if (!target) {
    showToast(t("chat.no_agent"));
    return;
  }
  const button = document.getElementById("handoff-create");
  button.disabled = true;
  try {
    const isView = chatState.handoffMode === "view";
    // 视图层显式传层（用户选了什么来源就带什么）；没有会话行时让后端 auto 兜底
    const layers = isView && info.sessions?.length ? buildOverlayLayers(info.sessions) : null;
    const result = await api(isView ? "/api/chat/overlay" : "/api/chat/handoff", {
      method: "POST",
      body: JSON.stringify(isView ? {
        target_source: target,
        workdir: info.workdir || null,
        ...(layers?.length ? { layers } : {}),
      } : {
        source_session: info.sourceSession,
        target_source: target,
        workdir: info.workdir || null,
        polish: document.getElementById("handoff-polish").checked,
      }),
    });
    document.getElementById("handoff-dialog").close();
    showToast(t(isView ? "overlay.created" : "handoff.created"));
    if (document.getElementById("view-chat").hidden) switchView("chat");
    await loadChatThreads();
    await selectThread(result.thread.id);
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("handoff.failed"));
  } finally {
    button.disabled = false;
  }
}

// ---- Markdown 迷你渲染器：先整体转义，再生成受控标签；正文不经过 innerHTML 原样注入 ----

function escapeHtml(text) {
  return String(text)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function markdownInlineHtml(escaped) {
  return escaped
    .split(/\n{2,}/)
    .map((paragraph) => {
      const body = paragraph
        .replace(/`([^`\n]+)`/g, "<code>$1</code>")
        .replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>")
        .replace(/\[([^\]\n]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="$2" target="_blank" rel="noopener noreferrer">$1</a>')
        .replaceAll("\n", "<br>");
      return `<p>${body}</p>`;
    })
    .join("");
}

function markdownToHtml(raw) {
  const text = String(raw ?? "");
  const parts = text.split("```");
  let html = "";
  for (let index = 0; index < parts.length; index++) {
    const segment = parts[index];
    if (index % 2 === 1) {
      const newline = segment.indexOf("\n");
      const lang = newline >= 0 ? segment.slice(0, newline).trim() : "";
      const code = (newline >= 0 ? segment.slice(newline + 1) : segment).replace(/\n$/, "");
      html += `<pre><code>${escapeHtml(code)}</code></pre>`;
    } else if (segment) {
      html += markdownInlineHtml(escapeHtml(segment));
    }
  }
  return html;
}

function snippetToHtml(snippet) {
  // 后端 snippet() 的 <mark> 包住的是原文；先转义再还原受控的 mark 标签。
  return escapeHtml(snippet).replaceAll("&lt;mark&gt;", "<mark>").replaceAll("&lt;/mark&gt;", "</mark>");
}

// 消息动作图标（编辑/删除/重新生成）
const MESSAGE_ACTION_ICONS = Object.freeze({
  edit: '<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M11.3 1.7l3 3L5.2 13.8H2.2v-3z"/><path d="M9.8 3.2l3 3"/></svg>',
  trash: '<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2 4h12M5.5 4V2.5h5V4M4 4l.7 10h6.6L12 4M6.5 6.8v4.7M9.5 6.8v4.7"/></svg>',
  regen: '<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M13.5 8a5.5 5.5 0 1 1-1.7-3.95M13.5 1.5v3h-3"/></svg>',
});

function makeMessageNode(role, html, { streaming = false, agent = null, showMeta = true, ts = "" } = {}) {
  // 布局参照主流聊天界面：用户消息=右侧气泡；助手消息=靠左，左上角
  // 只放 agent 图标（不渲染 "你/AGENT" 文字标签）。
  const node = element("div", `chat-msg role-${role}${streaming ? " is-streaming" : ""}`);
  if (role === "assistant" && agent && showMeta) {
    const meta = element("div", "chat-msg-meta");
    meta.append(makeToolMark(agent));
    node.append(meta);
  }
  const body = element("div", "md-body");
  body.innerHTML = html;
  node.append(body);
  if (ts) node.append(makeMsgTimeLine(role, ts, null));
  return node;
}

// 消息时间行：跨天显示 日期+时间，当天只显示 HH:mm；title 悬浮完整时间
function makeMsgTimeLine(role, ts, durationMs) {
  const date = new Date(ts);
  const valid = !Number.isNaN(date.getTime());
  const sameDay = valid && localDay(ts) === localDay(new Date().toISOString());
  const timeText = valid
    ? (sameDay ? formatTime(ts) : `${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")} ${formatTime(ts)}`)
    : "";
  const line = element("div", "chat-msg-time");
  if (role === "user") {
    line.textContent = valid ? t("chat.msg_time_sent", { time: timeText }) : "";
  } else {
    const duration = durationMs != null && durationMs > 0 ? formatDuration(durationMs) : null;
    line.textContent = valid
      ? (duration
          ? t("chat.msg_time_done", { time: timeText, duration })
          : timeText)
      : (duration ? t("chat.msg_duration_only", { duration }) : "");
  }
  if (valid) line.title = formatFullTime(ts);
  return line;
}

// 耗时：m:ss / h:mm:ss（语言中立）
function formatDuration(ms) {
  const total = Math.max(0, Math.round(ms / 1000));
  const seconds = total % 60;
  const minutes = Math.floor(total / 60) % 60;
  const hours = Math.floor(total / 3600);
  const pad = (n) => String(n).padStart(2, "0");
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(seconds)}` : `${minutes}:${pad(seconds)}`;
}

// 消息动作行：用户=编辑+删除；助手=重新生成（仅本线程消息，底层只读无动作）
function messageActionRow(thread, item, prevOwnUser) {
  const row = element("div", "chat-msg-actions");
  const make = (kind, title, fn) => {
    const button = element("button", "chat-msg-action");
    button.type = "button";
    button.title = title;
    button.innerHTML = MESSAGE_ACTION_ICONS[kind];
    button.addEventListener("click", fn);
    row.append(button);
  };
  if (item.role === "user") {
    make("edit", t("chat.msg_edit"), () => editMessage(thread, item));
    make("trash", t("chat.msg_delete"), () => rollbackDelete(thread, item));
  } else if (item.role === "assistant" && prevOwnUser) {
    make("regen", t("chat.msg_regenerate"), () => regenerateFrom(thread, prevOwnUser));
  }
  return row;
}

// ---- 会话消息查看器（详情弹窗内） ----

// ---- 通用确认对话框（阶段 2）：替代 window.confirm，Esc/取消=否，确定=是 ----
function confirmDialog(message) {
  return new Promise((resolve) => {
    const dialog = document.getElementById("confirm-dialog");
    document.getElementById("confirm-text").textContent = message;
    dialog.onclose = () => resolve(dialog.returnValue === "true");
    document.getElementById("confirm-ok").onclick = () => dialog.close("true");
    document.getElementById("confirm-cancel").onclick = () => dialog.close("");
    dialog.returnValue = ""; // 清掉上一次的 returnValue（close() 不重置它）
    dialog.showModal();
    document.getElementById("confirm-ok").focus();
  });
}

function resetDetailMessages(session) {
  const button = document.getElementById("load-messages");
  const exportButton = document.getElementById("export-session");
  const status = document.getElementById("detail-messages-status");
  const container = document.getElementById("detail-messages");
  container.replaceChildren();
  status.hidden = false;
  status.textContent = "";
  if (!state.workbench.content_enabled) {
    button.hidden = true;
    exportButton.hidden = true;
    status.textContent = t("messages.status_disabled");
    return;
  }
  button.hidden = false;
  exportButton.hidden = false;
  status.hidden = true;
  button.onclick = () => loadSessionMessages(session);
  exportButton.onclick = () => exportSession(session);
}

// ---- 导出 Markdown（阶段 2）：会话正文与对话线程，按需拉取 + 纯前端下载 ----

function downloadText(filename, content) {
  const blob = new Blob([content], { type: "text/markdown;charset=utf-8" });
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = filename;
  link.click();
  URL.revokeObjectURL(link.href);
}

function safeFilename(title) {
  const cleaned = (title || "").replace(/[\\/:*?"<>|\n\r]+/g, " ").trim().slice(0, 60);
  return cleaned || "export";
}

function messagesToMarkdown(title, messages) {
  const lines = [`# ${title}`, ""];
  for (const message of messages) {
    const who = message.role === "user" ? t("export.user") : t("export.assistant");
    lines.push(`## ${who}${message.created_at ? ` · ${message.created_at}` : ""}`, "", message.text || "", "");
  }
  return lines.join("\n");
}

async function exportSession(session) {
  if (!session) return;
  try {
    const result = await api(
      `/api/session/messages?source=${encodeURIComponent(session.source)}&session_id=${encodeURIComponent(session.session_id)}`,
    );
    if (result.status !== "ok") {
      showToast(t(`messages.status_${result.status}`) || result.status);
      return;
    }
    const title = sessionTitle(session);
    downloadText(`${safeFilename(title)}.md`, messagesToMarkdown(title, result.messages || []));
  } catch (error) {
    showToast(t("export.failed"));
  }
}

async function exportThread(thread) {
  if (!thread) return;
  try {
    const result = await api(`/api/chat/thread?id=${encodeURIComponent(thread.id)}`);
    const title = thread.title || t("chat.title");
    downloadText(`${safeFilename(title)}.md`, messagesToMarkdown(title, result.messages || []));
  } catch (error) {
    showToast(t("export.failed"));
  }
}

async function loadSessionMessages(session) {
  const button = document.getElementById("load-messages");
  const status = document.getElementById("detail-messages-status");
  const container = document.getElementById("detail-messages");
  button.hidden = true;
  status.hidden = false;
  status.textContent = t("messages.loading");
  let result;
  try {
    result = await api(
      `/api/session/messages?source=${encodeURIComponent(session.source)}&session_id=${encodeURIComponent(session.session_id)}`,
    );
  } catch (error) {
    status.textContent = t("messages.load_failed");
    return;
  }
  if (result.status === "ok") {
    status.hidden = true;
    container.replaceChildren();
    for (const message of result.messages) {
      container.append(makeMessageNode(message.role, markdownToHtml(message.text)));
    }
    if (!result.messages.length) {
      status.hidden = false;
      status.textContent = t("messages.empty");
    } else if (result.truncated) {
      status.hidden = false;
      status.textContent = t("messages.truncated");
    }
    container.scrollTop = 0;
    return;
  }
  status.textContent = t(`messages.status_${result.status}`) || result.status;
}

// ---- 全局全文搜索 ----

function bindGlobalSearch() {
  const input = document.getElementById("global-search");
  const panel = document.getElementById("search-results");
  const timer = { id: null };
  const close = () => { panel.hidden = true; input.dataset.highlight = ""; };
  const hits = () => [...panel.querySelectorAll(".search-hit")];
  const highlight = (index) => {
    const items = hits();
    if (!items.length) return;
    const next = (index + items.length) % items.length;
    items.forEach((item, i) => item.classList.toggle("is-highlighted", i === next));
    items[next].scrollIntoView({ block: "nearest" });
    input.dataset.highlight = String(next);
  };
  const openHighlighted = () => {
    const items = hits();
    if (!items.length) return;
    const index = Math.min(Number(input.dataset.highlight || 0), items.length - 1);
    items[index].click();
  };
  input.addEventListener("input", () => {
    clearTimeout(timer.id);
    input.dataset.highlight = "";
    const query = input.value.trim();
    if (!query) { close(); panel.replaceChildren(); return; }
    timer.id = setTimeout(() => runGlobalSearch(query).catch(() => {}), 250);
  });
  input.addEventListener("keydown", (event) => {
    if (event.key === "Escape") close();
    if (event.key === "ArrowDown") { event.preventDefault(); highlight(Number(input.dataset.highlight || -1) + 1); }
    if (event.key === "ArrowUp") { event.preventDefault(); highlight(Number(input.dataset.highlight || 1) - 1); }
    if (event.key === "Enter") { event.preventDefault(); openHighlighted(); }
  });
  document.addEventListener("click", (event) => {
    if (!event.target.closest(".global-search")) close();
  });
  // 快捷键：非输入场景按「/」聚焦全文搜索
  document.addEventListener("keydown", (event) => {
    if (event.key !== "/" || event.isComposing || event.ctrlKey || event.metaKey || event.altKey) return;
    const target = event.target;
    if (target instanceof HTMLElement &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT" ||
         target.isContentEditable || target.closest("dialog[open]"))) return;
    event.preventDefault();
    if (!input.disabled) input.focus();
  });
}

async function runGlobalSearch(query) {
  const panel = document.getElementById("search-results");
  let result;
  try {
    result = await api(`/api/search?q=${encodeURIComponent(query)}`);
  } catch (error) {
    return;
  }
  panel.replaceChildren();
  if (!result.available) {
    panel.append(element("p", "search-note", t("search.disabled")));
  } else if (!result.hits.length) {
    panel.append(element("p", "search-note", t("search.no_results")));
  } else {
    for (const hit of result.hits.slice(0, 8)) {
      const item = element("button", "search-hit");
      item.type = "button";
      const head = element("span", "search-hit-head");
      head.append(
        makeSourceBadge(hit.source),
        element("span", "search-hit-title", hit.session_title || t("session.unnamed")),
      );
      const snippet = element("span", "search-hit-snippet");
      snippet.innerHTML = snippetToHtml(hit.snippet);
      item.append(head, snippet);
      item.addEventListener("click", () => {
        panel.hidden = true;
        openSessionFromSearch(hit);
      });
      panel.append(item);
    }
    const footer = element("p", "search-note", t("search.result_count", { n: result.hits.length }));
    panel.append(footer);
    // 默认高亮第一条：Enter 直接打开
    const first = panel.querySelector(".search-hit");
    if (first) { first.classList.add("is-highlighted"); input.dataset.highlight = "0"; }
  }
  panel.hidden = false;
}

async function openSessionFromSearch(hit) {
  const known = state.sessions.find(
    (session) => session.source === hit.source && session.session_id === hit.session_id,
  );
  if (known) {
    showDetails(known, { autoLoadMessages: true });
    return;
  }
  const partial = {
    source: hit.source,
    session_id: hit.session_id,
    title: hit.session_title,
    workdir: hit.workdir || "",
    updated_at: hit.updated_at,
    __autoLoadMessages: true,
  };
  showDetails(partial, { autoLoadMessages: true });
}

// ---- 视图切换 ----

function switchView(view) {
  try { window.localStorage.setItem("session-trail.view", view); } catch (error) { /* 隐私模式 */ }
  document.body.dataset.view = view;
  document.getElementById("view-timeline").hidden = view !== "timeline";
  document.getElementById("view-chat").hidden = view !== "chat";
  const skillsView = document.getElementById("view-skills");
  if (skillsView) skillsView.hidden = view !== "skills";
  if (view === "skills") loadSkills().catch(() => {});
  for (const tab of document.querySelectorAll(".view-tab")) {
    const active = tab.dataset.view === view;
    tab.classList.toggle("is-active", active);
    tab.setAttribute("aria-selected", String(active));
  }
  if (view === "chat") {
    refreshChat()
      .then(() => {
        if (!chatState.activeThreadId) {
          setChatMode("start");
          loadStartConfig().catch(() => {});
        }
      })
      .catch(() => {});
  }
}

// ---- 对话（应用内聊天） ----

const chatState = {
  agents: [],
  threads: [],
  selectedAgent: null,
  workdirExpanded: false,
  configCache: {},
  startSettings: {},
  attachments: [],
  handoffSource: null,
  activeThreadId: null,
  activeThread: null,
  threadQuery: "",
  // 每个线程自己的进行中回合：threadId → { taskId, abort, text, thinking }
  // 后端每线程独立 ACP 会话，多线程并发跑是常态；UI 按线程路由渲染。
  streams: {},
  approvalTimers: {},
  thoughtNode: null,
  stepsNode: null,
};

// 起始页（AionUI 式）：问候 + Agent 胶囊 + 卡片输入框 + 示例指令；
// 选中线程后切换到 thread 模式（头部 + 消息流）。
function setChatMode(mode) {
  const startMode = mode === "start";
  document.getElementById("chat-area").classList.toggle("is-start", startMode);
  document.getElementById("chat-header").hidden = startMode;
  document.getElementById("chat-start").hidden = !startMode;
  document.getElementById("chat-messages").hidden = startMode;
  document.getElementById("workdir-toggle").hidden = !startMode;
  if (startMode) {
    document.getElementById("chat-agent-switch").hidden = true;
    document.getElementById("chat-agent-switch-menu").hidden = true;
    document.getElementById("workdir-row").hidden = !chatState.workdirExpanded;
    chatState.activeThread = null;
    chatState.activeThreadId = null;
    document.getElementById("chat-title").textContent = t("chat.title");
    document.getElementById("chat-context").textContent = "";
    document.getElementById("chat-messages").replaceChildren();
    for (const item of document.querySelectorAll(".thread-item")) item.classList.remove("is-active");
    chatState.thoughtNode = null;
    chatState.stepsNode = null;
    syncComposerState(); // 起始页没有"当前线程"，按钮状态按无回合复位
    checkWorkdirHistory().catch(() => {}); // 交接面板的来源/计数会过期，进起始页时刷新
  } else {
    document.getElementById("workdir-row").hidden = true;
    document.getElementById("workdir-history").hidden = true;
  }
  updateComposerPlaceholder();
  if (startMode) loadStartConfig().catch(() => {});
}

async function refreshChat() {
  await loadChatCapabilities();
  await loadChatThreads();
}

async function loadChatCapabilities() {
  let result = { agents: [] };
  try {
    result = await api("/api/chat/capabilities");
  } catch (error) {
    /* 状态栏已提示 */
  }
  chatState.agents = result.agents || [];
  const available = chatState.agents.filter((agent) => agent.available);
  const pills = document.getElementById("agent-pills");
  pills.replaceChildren();
  // 全量渲染（含未安装的）：置灰展示，用户能看清"有哪些、缺哪些"。
  if (!available.some((agent) => agent.source === chatState.selectedAgent)) {
    chatState.selectedAgent = available[0]?.source ?? null;
  }
  for (const agent of chatState.agents) {
    const pill = element("button", "agent-pill");
    pill.type = "button";
    pill.dataset.source = agent.source;
    pill.disabled = !agent.available;
    const isActive = agent.source === chatState.selectedAgent;
    pill.classList.toggle("is-active", isActive);
    if (!agent.available) pill.classList.add("is-unavailable");
    pill.title = agent.available ? "" : t("chat.agent_missing_hint");
    pill.append(makeToolMark(agent.source), element("span", "", sourceLabel(agent.source)));
    const quotaTag = quotaBadge(agent);
    if (quotaTag) pill.append(quotaTag);
    if (agent.available) {
      pill.addEventListener("click", () => {
        chatState.selectedAgent = agent.source;
        for (const item of pills.querySelectorAll(".agent-pill")) {
          item.classList.toggle("is-active", item.dataset.source === agent.source);
        }
        updateComposerPlaceholder();
        loadStartConfig().catch(() => {});
      });
    }
    pills.append(pill);
  }
  if (!available.length) {
    pills.append(element("span", "pill-empty", t("chat.no_agent")));
  }
  updateComposerPlaceholder();
}

async function loadChatThreads() {
  let result = { threads: [] };
  try {
    result = await api("/api/chat/threads");
  } catch (error) {
    /* 保留现有列表 */
  }
  chatState.threads = result.threads || [];
  renderThreadList();
}

// 线程列表渲染（搜索框为纯前端过滤：标题/目录即输即滤，两版后端都可用）
function renderThreadList() {
  const query = chatState.threadQuery.trim().toLowerCase();
  const visible = query
    ? chatState.threads.filter(
        (thread) =>
          (thread.title || "").toLowerCase().includes(query) ||
          (thread.workdir || "").toLowerCase().includes(query),
      )
    : chatState.threads;
  const list = document.getElementById("thread-list");
  list.replaceChildren();
  document.getElementById("threads-empty").hidden = visible.length !== 0;
  for (const thread of visible) {
    const item = element("div", "thread-item");
    item.tabIndex = 0;
    item.setAttribute("role", "button");
    item.dataset.threadId = thread.id;
    if (thread.id === chatState.activeThreadId) item.classList.add("is-active");
    const body = element("span", "thread-body");
    const titleEl = element("span", "thread-title", thread.title || t("chat.title"));
    titleEl.title = thread.title || t("chat.title");
    const pathLine = element("span", "thread-path", thread.workdir || "");
    pathLine.title = thread.workdir || "";
    if (!thread.workdir) pathLine.hidden = true;
    // 审批可见性：挂起审批的线程在 meta 行前置醒目提示（阶段 1 接线）
    const pending = thread.approvals_pending ?? 0;
    let metaText = `${sourceLabel(thread.source)} · ${formatTime(thread.updated_at)}`;
    if (pending > 0) {
      metaText = `${t("chat.approvals_pending_badge", { n: pending })} · ${metaText}`;
      item.title = t("chat.approvals_pending_badge", { n: pending });
      item.setAttribute("aria-label", metaText);
    }
    body.append(
      titleEl,
      pathLine,
      element("span", "thread-meta" + (pending > 0 ? " has-approval" : ""), metaText),
    );
    item.append(makeToolMark(thread.source), body);
    item.addEventListener("click", () => selectThread(thread.id).catch(() => {}));
    item.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        selectThread(thread.id).catch(() => {});
      }
    });
    attachThreadContextMenu(item, thread, titleEl);
    list.append(item);
  }
}

// 线程条目右键菜单：重命名 / 归档 / 导出 / 删除。仅 thread_actions 能力开启时启用
// （Rust 后端专属能力；Python 版无这些端点，前端自动退化为无菜单）
function attachThreadContextMenu(item, thread, titleEl) {
  if (!state.workbench.thread_actions) return;
  const entries = () => [
    { label: t("chat.thread_rename"), run: () => renameThreadInline(item, thread, titleEl) },
    { label: t("chat.thread_archive"), run: () => archiveThread(thread) },
    { label: t("export.thread_item"), run: () => exportThread(thread) },
    { label: t("chat.thread_delete"), run: () => deleteThread(thread) },
  ];
  item.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    event.stopPropagation();
    openThreadMenu(event.clientX, event.clientY, entries());
  });
  // 键盘可达：焦点在条目上按 ContextMenu 键 / Shift+F10 等效于右键
  item.addEventListener("keydown", (event) => {
    if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) return;
    event.preventDefault();
    const rect = item.getBoundingClientRect();
    openThreadMenu(rect.left + 24, rect.top + rect.height / 2, entries());
  });
}

// 全局唯一的右键菜单浮层（挂在 body 上，避免被侧栏 overflow 裁掉）
let threadMenu = null;
function closeThreadMenu() {
  if (threadMenu) threadMenu.hidden = true;
}
function openThreadMenu(x, y, entries) {
  if (!threadMenu) {
    threadMenu = element("div", "thread-context-menu");
    threadMenu.setAttribute("role", "menu");
    threadMenu.hidden = true;
    document.body.append(threadMenu);
  }
  threadMenu.replaceChildren();
  for (const entry of entries) {
    const button = element("button", "session-action-item", entry.label);
    button.type = "button";
    button.setAttribute("role", "menuitem");
    button.addEventListener("click", (event) => {
      event.stopPropagation();
      closeThreadMenu();
      entry.run();
    });
    threadMenu.append(button);
  }
  threadMenu.hidden = false;
  // 贴边翻转：超出视口时向内收
  const rect = threadMenu.getBoundingClientRect();
  const left = Math.max(8, Math.min(x, window.innerWidth - rect.width - 8));
  const top = Math.max(8, Math.min(y, window.innerHeight - rect.height - 8));
  threadMenu.style.left = `${left}px`;
  threadMenu.style.top = `${top}px`;
}

function renameThreadInline(item, thread, titleEl) {
  const input = document.createElement("input");
  input.type = "text";
  input.maxLength = 60;
  input.value = thread.title || "";
  input.className = "thread-rename-input";
  titleEl.replaceChildren(input);
  input.focus();
  input.select();
  const commit = async () => {
    const title = input.value.trim();
    if (!title || title === thread.title) {
      renderThreadList();
      return;
    }
    try {
      await api("/api/chat/threads/rename", {
        method: "POST",
        body: JSON.stringify({ thread_id: thread.id, title }),
      });
      thread.title = title;
      if (chatState.activeThreadId === thread.id) {
        const headerTitle = document.getElementById("chat-title");
        headerTitle.textContent = title;
        headerTitle.title = title;
        if (chatState.activeThread) chatState.activeThread.title = title;
      }
      renderThreadList();
      showToast(t("toast.thread_renamed"));
    } catch (error) {
      showToast(t("toast.thread_rename_failed"));
      renderThreadList();
    }
  };
  input.addEventListener("click", (event) => event.stopPropagation());
  input.addEventListener("keydown", (event) => {
    event.stopPropagation();
    if (event.key === "Enter") {
      event.preventDefault();
      commit();
    } else if (event.key === "Escape") {
      renderThreadList();
    }
  });
  input.addEventListener("blur", commit);
}

async function selectThread(threadId) {
  chatState.activeThreadId = threadId;
  let result;
  try {
    result = await api(`/api/chat/thread?id=${encodeURIComponent(threadId)}`);
  } catch (error) {
    showToast(t("chat.thread_load_failed"));
    return;
  }
  setChatMode("thread");
  for (const item of document.querySelectorAll(".thread-item")) {
    item.classList.toggle("is-active", item.dataset.threadId === threadId);
  }
  const thread = result.thread;
  chatState.activeThread = thread;
  const header = document.getElementById("chat-header");
  const headerInner = header.querySelector(".chat-header-inner") || header;
  const existingMark = headerInner.querySelector(".tool-mark");
  if (existingMark) existingMark.remove();
  headerInner.prepend(makeToolMark(thread.source));
  const titleEl = document.getElementById("chat-title");
  titleEl.textContent = thread.title || t("chat.title");
  titleEl.title = thread.title || t("chat.title");
  // 项目路径：标题下方显著显示（文件夹图标 + 等宽完整路径）
  const workdirLine = document.getElementById("chat-workdir-line");
  if (thread.workdir) {
    workdirLine.hidden = false;
    workdirLine.title = thread.workdir;
    const icon = element("span", "chat-workdir-icon");
    icon.innerHTML = FOLDER_SVG;  // SVG 需 innerHTML 插入(textContent 会当纯文本)
    workdirLine.replaceChildren(icon, element("span", "chat-workdir-text", thread.workdir));
  } else {
    workdirLine.hidden = true;
  }
  document.getElementById("chat-context").textContent =
    `${sourceLabel(thread.source)} · ${formatTime(thread.updated_at)}`;
  const container = document.getElementById("chat-messages");
  container.replaceChildren();
  chatState.thoughtNode = null;
  chatState.stepsNode = null;
  document.getElementById("chat-approvals").replaceChildren();
  // 打开线程即轮询审批（此前只在发消息时启动——挂着审批的线程重开后
  // 卡片永远不出现，正是 2026-12-08 事故里用户看不见审批的洞之一）
  startApprovalPolling(threadId);
  // 会话视图：底层历史(只读)与本线程消息按时间归并混排；
  // 同时刻底层在前，无时间戳的底层视为最早。
  const underlay = Array.isArray(result.underlay) ? result.underlay : [];
  const merged = [
    ...underlay.map((item) => ({ ...item, kind: "underlay", ts: item.timestamp || "" })),
    ...result.messages.map((item) => ({ ...item, kind: "own", ts: item.created_at || "" })),
  ].sort((a, b) => {
    // 按真实时刻比较（Date.parse 容忍 +00:00/+08:00 混排）；
    // 字符串比较会被非 UTC 时区的时间戳打乱顺序
    const at = Date.parse(a.ts) || 0;
    const bt = Date.parse(b.ts) || 0;
    if (at !== bt) return at < bt ? -1 : 1;
    return a.kind === "underlay" ? -1 : 1;
  });
  let dividerDone = !underlay.length;
  let prevSpeaker = null; // 上一个渲染消息的身份：连续同源助手消息只显示一次头像
  let lastOwnUser = null; // 最近一条本线程用户消息（助手的"重新生成"以它为基准）
  for (const item of merged) {
    if (item.kind === "underlay") {
      const source = item.source || thread.source;
      const node = makeMessageNode(item.role, markdownToHtml(item.text), {
        agent: source,
        showMeta: !(item.role === "assistant" && prevSpeaker === source),
        ts: item.ts || "",
      });
      node.classList.add("is-underlay");
      container.append(node);
      prevSpeaker = item.role === "assistant" ? source : "user";
      continue;
    }
    if (!dividerDone) {
      dividerDone = true;
      container.append(element("div", "chat-view-divider", t("overlay.divider")));
      prevSpeaker = null; // 分隔线重新开头像
    }
    if (item.role === "system" && String(item.text || "").startsWith("[compaction-point]")) {
      continue; // 内部长会话治理标记，不在对话流里刷屏展示
    }
    const showMeta = !(item.role === "assistant" && prevSpeaker === thread.source);
    let node;
    if (item.role === "assistant") {
      const blocks = normalizeMessageBlocks(item);
      node = makeAssistantBlocksNode(blocks, {
        agent: thread.source,
        showMeta,
        ts: item.ts || "",
        durationMs: item.duration_ms,
      });
    } else {
      node = makeMessageNode(item.role, markdownToHtml(item.text), {
        agent: thread.source,
        showMeta,
        ts: item.ts || "",
      });
    }
    // 消息动作（图标，悬停浮现）：用户=编辑+删除；助手=重新生成。
    // 底层只读消息无动作。重新生成需要它前面有一条本线程用户消息。
    const prevOwnUser = (item.role === "assistant" && lastOwnUser) ? { ...lastOwnUser } : null;
    if (item.id) {
      node.append(messageActionRow(thread, item, prevOwnUser));
    }
    container.append(node);
    prevSpeaker = item.role === "assistant" ? thread.source : "user";
    if (item.role === "user" && item.id) {
      lastOwnUser = { id: item.id, text: item.text, attachments: item.attachments || [] };
    }
    if (item.attachments && item.attachments.length) {
      renderMessageAttachments(node, item.attachments, { previewByUrl: true });
    }
  }
  container.scrollTop = container.scrollHeight;
  // 该线程回合进行中：把累计的有序过程块（思考/工具/正文）接回视图，
  // 后续流式事件从这里继续增量渲染。
  const stream = chatState.streams[threadId];
  if (stream) {
    if (stream.blocks && stream.blocks.length) {
      const bubble = makeAssistantBlocksNode(stream.blocks, {
        streaming: true,
        agent: thread.source,
        showMeta: prevSpeaker !== thread.source,
      });
      container.append(bubble);
    } else {
      showTypingIndicator();
    }
  }
  syncComposerState();
  updateComposerPlaceholder();
  loadThreadConfig(thread).catch(() => {});
  renderAgentSwitch(thread);
  renderViewChip(thread);
}

// 会话视图标记 + 刷新按钮（thread.overlay_ref 存在时显示）
function renderViewChip(thread) {
  const chip = document.getElementById("view-chip");
  const refresh = document.getElementById("view-refresh");
  if (!chip || !refresh) return;
  let layers = [];
  if (thread.overlay_ref) {
    try { layers = JSON.parse(thread.overlay_ref).layers || []; } catch (error) { layers = []; }
  }
  const has = Array.isArray(layers) && layers.length > 0;
  chip.hidden = !has;
  refresh.hidden = !has;
  if (!has) return;
  const sources = [...new Set(layers.map((item) => item.source || item.kind || ""))].filter(Boolean).join("、");
  chip.textContent = `◈ ${t("overlay.badge")} · ${layers.length}`;
  chip.title = t("overlay.layers_title", { n: String(layers.length), sources });
  refresh.onclick = async () => {
    refresh.disabled = true;
    try {
      await api("/api/chat/overlay/refresh", {
        method: "POST",
        body: JSON.stringify({ thread_id: thread.id }),
      });
      showToast(t("overlay.refreshed"));
      await selectThread(thread.id);
    } catch (error) {
      showToast(t("overlay.refresh_failed"));
    } finally {
      refresh.disabled = false;
    }
  };
}

// ---- 消息动作：回滚删除 / 编辑预填 / 重新生成 ----

async function rollbackDelete(thread, item) {
  if (!(await confirmDialog(t("chat.msg_delete_confirm")))) return;
  try {
    await api("/api/chat/messages/delete", {
      method: "POST",
      body: JSON.stringify({ thread_id: thread.id, message_id: item.id }),
    });
    await selectThread(thread.id);
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("chat.msg_delete_failed"));
  }
}

async function editMessage(thread, item) {
  if (!(await confirmDialog(t("chat.msg_edit_confirm")))) return;
  try {
    await api("/api/chat/messages/delete", {
      method: "POST",
      body: JSON.stringify({ thread_id: thread.id, message_id: item.id }),
    });
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("chat.msg_delete_failed"));
    return;
  }
  // 回滚完成：原文预填编辑框（附件一并回填为路径引用），由用户改后自行发送
  const input = document.getElementById("chat-input");
  input.value = item.text;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  chatState.attachments = (item.attachments || [])
    .filter((att) => att.path)
    .map((att) => ({ kind: att.kind || "upload", name: att.name, path: att.path, mime: att.mime }));
  renderAttachList();
  showToast(t("chat.msg_edit_rolled_back"));
  await selectThread(thread.id);
  input.focus();
}

async function regenerateFrom(thread, userMsg) {
  if (chatState.streams[thread.id]) return;
  if (!(await confirmDialog(t("chat.msg_regen_confirm")))) return;
  setChatMode("thread");
  try {
    await api("/api/chat/messages/delete", {
      method: "POST",
      body: JSON.stringify({ thread_id: thread.id, message_id: userMsg.id }),
    });
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("chat.msg_delete_failed"));
    return;
  }
  // 先按数据库最新残留重绘一次消息流，清掉刚删除的旧提问与旧回复气泡，避免页面上出现重复提问
  await selectThread(thread.id);
  chatState.streams[thread.id] = { taskId: null, abort: null, cancelTimer: null, text: "", thinking: "", blocks: [] };
  syncComposerState();
  chatState.thoughtNode = null;
  chatState.stepsNode = null;
  const attachmentsPayload = (userMsg.attachments || [])
    .filter((att) => att.path)
    .map((att) => ({ kind: att.kind || "upload", name: att.name, path: att.path, mime: att.mime }));
  const bubble = makeMessageNode("user", markdownToHtml(userMsg.text), {
    ts: new Date().toISOString(),
  });
  if (attachmentsPayload.length) {
    renderMessageAttachments(bubble, attachmentsPayload, { previewByUrl: false });
  }
  const container = document.getElementById("chat-messages");
  container.append(bubble);
  showTypingIndicator();
  startApprovalPolling(thread.id);
  try {
    const result = await api("/api/chat/send", {
      method: "POST",
      body: JSON.stringify({
        thread_id: thread.id,
        prompt: userMsg.text,
        attachments: attachmentsPayload.length ? attachmentsPayload : undefined,
      }),
    });
    chatState.streams[thread.id].taskId = result.task_id;
  } catch (error) {
    delete chatState.streams[thread.id];
    syncComposerState();
    removeTypingIndicator();
    stopApprovalPolling(thread.id);
    container.append(element("div", "chat-error", error.payload?.message ? tb(error.payload.message) : t("chat.send_failed")));
    return;
  }
  await consumeTaskStream(thread.id);
}

// 线程内换 Agent（额度用完/换工具场景）：历史保留，新 agent 接手
// 换 Agent：点击按钮展开候选菜单（自定义弹层，点选才切换）——原生
// select 在此处多次出现点击即触发/监听器堆叠的怪异行为，弃用。
function renderAgentSwitch(thread) {
  const wrap = document.getElementById("chat-agent-switch");
  if (!wrap) return;
  const button = document.getElementById("chat-agent-switch-button");
  const menu = document.getElementById("chat-agent-switch-menu");
  if (!button || !menu) return;
  menu.replaceChildren();
  const candidates = chatState.agents.filter(
    (agent) => agent.available && agent.source !== thread.source,
  );
  if (!candidates.length) { wrap.hidden = true; return; }
  wrap.hidden = false;
  button.disabled = false;  // 每次渲染重置（上次切换的禁用态不残留）
  button.replaceChildren(
    makeToolMark(thread.source),
    element("span", "agent-switch-name", sourceLabel(thread.source)),
    element("span", "agent-switch-caret", "▾"),
  );
  button.title = t("chat.switch_to");
  for (const agent of candidates) {
    const entry = element("button", "agent-switch-item");
    entry.type = "button";
    entry.append(makeToolMark(agent.source), element("span", "", sourceLabel(agent.source)));
    entry.addEventListener("click", async () => {
      menu.hidden = true;
      button.disabled = true;
      try {
        await api("/api/chat/agent", {
          method: "POST",
          body: JSON.stringify({ thread_id: thread.id, agent: agent.source }),
        });
        showToast(t("chat.agent_switched", { agent: sourceLabel(agent.source) }));
        const systemNote = element("div", "chat-error", t("chat.agent_switched_note", { agent: sourceLabel(agent.source) }));
        systemNote.classList.add("chat-switch-note");
        document.getElementById("chat-messages").append(systemNote);
        loadChatThreads().catch(() => {});
        await selectThread(thread.id);
      } catch (error) {
        showToast(error.payload?.message ? tb(error.payload.message) : t("chat.switch_failed"));
        button.disabled = false;
      }
    });
    menu.append(entry);
  }
  button.onclick = () => { menu.hidden = !menu.hidden; };
}

async function createThread() {
  const source = chatState.selectedAgent;
  if (!source) {
    showToast(t("chat.no_agent"));
    return null;
  }
  const workdir = document.getElementById("chat-workdir").value.trim();
  try {
    const result = await api("/api/chat/new", {
      method: "POST",
      body: JSON.stringify({
        source,
        workdir: workdir || null,
        settings: chatState.startSettings,
        respect_quota: true,
      }),
    });
    await loadChatThreads();
    await selectThread(result.thread.id);
    return result.thread;
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("chat.create_failed"));
    return null;
  }
}

// ---- 附件（路径引用优先，内容上传兜底）----

function renderAttachList() {
  const wrap = document.getElementById("chat-attach-list");
  if (!wrap) return;
  wrap.replaceChildren();
  wrap.hidden = !chatState.attachments.length;
  chatState.attachments.forEach((att, index) => {
    const chip = element("span", "attach-chip");
    chip.append(
      element("span", "attach-icon", att.kind === "path" ? "🔗" : "📄"),
      element("span", "attach-name", att.name),
    );
    const remove = element("button", "attach-remove", "×");
    remove.type = "button";
    remove.title = t("chat.attach_remove");
    remove.addEventListener("click", () => {
      chatState.attachments.splice(index, 1);
      renderAttachList();
    });
    chip.append(remove);
    wrap.append(chip);
  });
}

function addPathAttachment(path, name) {
  if (chatState.attachments.length >= 8) {
    showToast(t("chat.attach_too_many"));
    return;
  }
  if (chatState.attachments.some((item) => item.path === path)) return;
  chatState.attachments.push({ kind: "path", name: name || path.split("/").pop() || path, path });
  renderAttachList();
}

function addContentAttachments(files) {
  for (const file of files) {
    if (chatState.attachments.length >= 8) {
      showToast(t("chat.attach_too_many"));
      break;
    }
    if (file.size > 6 * 1024 * 1024) {
      showToast(t("chat.attach_too_large"));
      continue;
    }
    chatState.attachments.push({ kind: "upload", name: file.name, mime: file.type || "", file });
  }
  renderAttachList();
}

// file:// 地址 → 本机绝对路径；其他 scheme 或无路径返回 null。
function fileUrlToPath(value) {
  const text = String(value || "").trim();
  if (!/^file:\/\//i.test(text)) return null;
  try {
    const url = new URL(text);
    if (url.protocol !== "file:" || (url.host && url.host !== "localhost")) return null;
    try {
      return decodeURIComponent(url.pathname) || null;
    } catch (error) {
      return url.pathname || null; // 已解码的路径里带 % 字符
    }
  } catch (error) {
    return null;
  }
}

// 拖放数据 → 附件原料：File 走内容上传，file:// 地址走路径引用（与 ＋附件 一致，零拷贝、无 6MB 限制）。
// - Chrome/WebView2：drop 时 dataTransfer.files 有文件。
// - WebKitGTK（Linux 托盘窗口）：files 为空、uri-list 被清空，只剩 text/html 里 <a> 的文本
//   还带着 file:// 地址；有原生桥（tray/app.py）时等桥给路径，没有才解析这段文本兜底。
function collectDroppedItems(dataTransfer) {
  const result = { files: [], paths: [], folders: 0 };
  const items = Array.from(dataTransfer?.items || []);
  for (const item of items) {
    if (item.kind !== "file") continue;
    const entry = item.webkitGetAsEntry ? item.webkitGetAsEntry() : item.mozGetAsEntry ? item.mozGetAsEntry() : null;
    if (entry && entry.isDirectory) {
      result.folders += 1;
      continue;
    }
    const file = item.getAsFile();
    if (file) result.files.push(file);
  }
  if (!items.length) result.files.push(...Array.from(dataTransfer?.files || []));

  if (!window.__sessionTrailNativeDnd) {
    const paths = new Set();
    const candidates = [dataTransfer?.getData("text/uri-list"), dataTransfer?.getData("text/plain")];
    const html = dataTransfer?.getData("text/html");
    // DOMParser 解析出的文档是惰性的：不执行脚本、不加载图片，拖入的链接内容不会在这里跑起来
    if (html) candidates.push(new DOMParser().parseFromString(html, "text/html").body?.textContent || "");
    for (const text of candidates) {
      for (const token of String(text || "").split(/\s+/)) {
        const path = fileUrlToPath(token);
        if (path) paths.add(path);
      }
    }
    result.paths.push(...paths);
  }
  return result;
}

function addDroppedItems({ files, paths, folders }) {
  for (const path of paths) addPathAttachment(path);
  addContentAttachments(files);
  if (folders) showToast(t("chat.attach_folder_unsupported"));
  else if (!files.length && !paths.length && !window.__sessionTrailNativeDnd) {
    showToast(t("chat.attach_drop_unreadable"));
  }
}

// 托盘原生桥：GTK 层拿到的本机文件路径（folders 是被挡下的文件夹数量）。
window.sessionTrailNativeDrop = (payload) => {
  const paths = Array.isArray(payload?.paths) ? payload.paths : [];
  const folders = Number(payload?.folders) || 0;
  for (const path of paths) addPathAttachment(path);
  if (folders) showToast(t("chat.attach_folder_unsupported"));
};

function readUploadAttachment(att) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = String(reader.result || "");
      resolve({ kind: "upload", name: att.name, mime: att.mime, data: dataUrl.split(",")[1] || "", preview: dataUrl });
    };
    reader.onerror = () => reject(new Error("read failed"));
    reader.readAsDataURL(att.file);
  });
}

function renderMessageAttachments(parent, attachments, { previewByUrl = false } = {}) {
  if (!attachments || !attachments.length) return;
  const box = element("div", "chat-msg-attachments");
  for (const att of attachments) {
    if (att.kind === "upload" && att.mime && att.mime.startsWith("image/")) {
      const img = document.createElement("img");
      img.className = "chat-msg-image";
      img.alt = att.name;
      img.src = previewByUrl ? `/api/chat/file?name=${encodeURIComponent(att.rel || "")}` : att.preview || "";
      box.append(img);
    } else {
      const chip = element("span", "attach-chip", `${att.kind === "path" ? "🔗" : "📄"} ${att.name}`);
      // 文本类文件（md/txt/log/json）且带 uploads 内相对引用：点击打开查看器
      if (att.rel && /\.(md|txt|log|json)$/i.test(att.name || "")) {
        chip.classList.add("is-clickable");
        chip.title = t("chat.attachment_open");
        chip.addEventListener("click", () => openAttachmentViewer(att.name, att.rel));
      }
      box.append(chip);
    }
  }
  parent.append(box);
}

// 附件查看器：文本类文件拉取内容渲染（md 渲染为富文本，其余纯文本）
async function openAttachmentViewer(name, rel) {
  let content = "";
  try {
    const response = await fetch(`/api/chat/file?name=${encodeURIComponent(rel)}`, {
      headers: { "X-Session-Trail-Key": apiKey },
    });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    content = await response.text();
  } catch (error) {
    showToast(t("chat.attachment_failed"));
    return;
  }
  const dialog = document.getElementById("file-dialog");
  document.getElementById("file-dialog-title").textContent = name;
  const body = document.getElementById("file-dialog-body");
  if (/\.md$/i.test(name)) {
    body.innerHTML = `<div class="md-body">${markdownToHtml(content)}</div>`;
  } else {
    body.replaceChildren();
    const pre = document.createElement("pre");
    pre.className = "file-dialog-pre";
    pre.textContent = content;
    body.append(pre);
  }
  dialog.showModal();
}

// 额度油表（Orbital quotaDisplay 诚实规则）：显示剩余量；limited 红、
// weekly 剩更少才显示；无快照/过期 = 不显示（未知≠正常）
function quotaBadge(agent) {
  const quota = agent.quota;
  if (!quota) return null;
  const windows = quota.windows || {};
  const nowSec = Date.now() / 1000;
  const alive = (w) => w && (w.resets_at === null || w.resets_at === undefined || w.resets_at > nowSec);
  const five = alive(windows.five_hour) ? windows.five_hour : null;
  const weekly = alive(windows.weekly) ? windows.weekly : null;
  let chosen = five;
  if (weekly && (!chosen || (100 - weekly.used_pct) < (100 - chosen.used_pct))) chosen = weekly;
  if (!chosen) return null;
  const left = Math.max(0, 100 - chosen.used_pct);
  const tag = element("span", `quota-badge ${quota.limited ? "is-limited" : left < 20 ? "is-low" : ""}`, `${left}%`);
  tag.title = quota.limited ? t("quota.limited_hint") : t("quota.left_hint");
  return tag;
}

// ---- 目录感知：工作目录里有其他 agent 的历史会话时提示交接 ----

async function checkWorkdirHistory() {
  const panel = document.getElementById("workdir-history");
  if (!panel) return;
  const workdir = document.getElementById("chat-workdir").value.trim();
  if (!workdir || chatState.activeThreadId) { panel.hidden = true; return; }
  let result;
  try {
    result = await api(`/api/workdir/sessions?workdir=${encodeURIComponent(workdir)}`);
  } catch (error) {
    panel.hidden = true;
    return;
  }
  // 只提示其他 agent 的（本 agent 的会话线程列表里已可见）
  const others = (result.sessions || []).filter((s) => s.source !== chatState.selectedAgent);
  panel.replaceChildren();
  if (!others.length) { panel.hidden = true; return; }
  const bySource = new Map();
  for (const s of others) {
    if (!bySource.has(s.source)) bySource.set(s.source, []);
    bySource.get(s.source).push(s);
  }
  // 选择模型：来源可勾选（一个/多个/全部），勾选后 CTA 交接给当前选中的 Agent
  const selected = new Set();
  const head = element("div", "workdir-history-head");
  head.append(element("span", "workdir-history-title", t("workdir.history_detected")));
  const selectAll = element("button", "workdir-history-selectall text-button");
  selectAll.type = "button";
  head.append(selectAll);
  panel.append(head);
  const sources = element("div", "workdir-history-sources");
  const chips = new Map();
  const cta = element("button", "workdir-history-cta button button-accent");
  cta.type = "button";
  cta.hidden = true;
  const sync = () => {
    for (const [source, chip] of chips) {
      chip.classList.toggle("is-active", selected.has(source));
    }
    const all = selected.size === chips.size;
    selectAll.textContent = all ? t("workdir.history_clear") : t("workdir.history_select_all");
    cta.hidden = !selected.size;
    if (selected.size) cta.textContent = t("workdir.history_handoff_cta", { n: String(selected.size) });
  };
  for (const [source, sessions] of bySource) {
    const chip = element("button", "workdir-history-chip");
    chip.type = "button";
    chip.append(
      makeToolMark(source),
      element("span", "", `${sourceLabel(source)} · ${sessions.length}`),
    );
    chip.addEventListener("click", () => {
      if (selected.has(source)) selected.delete(source);
      else selected.add(source);
      sync();
    });
    chips.set(source, chip);
    sources.append(chip);
  }
  selectAll.addEventListener("click", () => {
    const all = selected.size === chips.size;
    if (all) selected.clear();
    else for (const source of chips.keys()) selected.add(source);
    sync();
  });
  cta.addEventListener("click", () => {
    // 展开选中的会话行（组内已是新→旧），交给对话框：单来源简报/视图可选，多来源仅视图
    const picked = others.filter((s) => selected.has(s.source));
    openHandoffDialog(picked, workdir);
  });
  panel.append(sources, cta);
  sync();
  panel.hidden = false;
}



function updateComposerPlaceholder() {
  const input = document.getElementById("chat-input");
  const thread = chatState.activeThread;
  const agent = thread ? thread.source : chatState.selectedAgent;
  input.placeholder = agent
    ? t("chat.input_placeholder_agent", { agent: sourceLabel(agent) })
    : t("chat.input_placeholder");
}

// ---- 文件夹选择器（服务端目录浏览；浏览器拿不到绝对路径，由本机服务代劳）----

const fsState = {
  path: null,
  parent: null,
  mode: "dir",
  onChoose: null,
  // 隐藏文件显隐（记忆偏好；点开头的文件/目录默认折叠）
  showHidden: (() => {
    try { return window.localStorage.getItem("session-trail.fsHidden") === "1"; } catch (error) { return false; }
  })(),
};

async function fsNavigate(path) {
  let result;
  try {
    const fileParam = fsState.mode === "file" ? "&files=1" : "";
    const query = path ? `?path=${encodeURIComponent(path)}${fileParam}` : (fileParam ? `?files=1` : "");
    result = await api(`/api/fs/list${query}`);
  } catch (error) {
    showToast(t("fs.unreadable"));
    // 地址栏手输的坏路径：回退到最后一个可用目录
    const input = document.getElementById("fs-current");
    if (input && fsState.path) input.value = fsState.path;
    return;
  }
  fsState.path = result.path;
  fsState.parent = result.parent;
  const currentInput = document.getElementById("fs-current");
  if (currentInput) currentInput.value = result.path;
  document.getElementById("fs-up").disabled = !result.parent;
  const entries = result.entries.filter(
    (entry) => fsState.showHidden || !entry.name.startsWith("."),
  );
  const list = document.getElementById("fs-list");
  list.replaceChildren();
  if (!entries.length) {
    const emptyText = result.entries.length ? t("fs.hidden_only") : t("fs.empty");
    list.append(element("p", "fs-empty", emptyText));
  }
  for (const entry of entries) {
    const row = element("button", `fs-entry${entry.is_dir ? "" : " fs-entry-file"}`);
    row.type = "button";
    row.append(
      element("span", "fs-entry-icon", entry.is_dir ? "▸" : "📄"),
      element("span", "fs-entry-name", entry.name),
    );
    row.addEventListener("click", () => {
      if (!entry.is_dir) {
        // 文件模式：选中文件（零拷贝路径引用），目录则继续导航。
        if (fsState.mode === "file" && fsState.onChoose) {
          fsState.onChoose(entry);
          document.getElementById("fs-dialog").close();
        }
        return;
      }
      fsNavigate(entry.path).catch(() => {});
    });
    list.append(row);
  }
  const recents = document.getElementById("fs-recents");
  recents.replaceChildren();
  for (const recent of result.recents || []) {
    const chip = element("button", "chip-toggle fs-recent", recent.workdir);
    chip.type = "button";
    chip.title = recent.workdir;
    chip.addEventListener("click", () => fsNavigate(recent.workdir).catch(() => {}));
    recents.append(chip);
  }
}

function openFsDialog(mode, onChoose) {
  fsState.mode = mode;
  fsState.onChoose = onChoose || null;
  const title = document.getElementById("fs-title");
  if (title) title.textContent = mode === "file" ? t("fs.pick_file_title") : t("fs.pick_title");
  fsNavigate(null).catch(() => {});
  document.getElementById("fs-dialog").showModal();
}

function bindFsDialog() {
  const dialog = document.getElementById("fs-dialog");
  if (!dialog) return;
  document.getElementById("fs-browse").addEventListener("click", () => {
    const current = document.getElementById("chat-workdir").value.trim();
    fsState.mode = "dir";
    fsState.onChoose = null;
    fsNavigate(current || null).catch(() => {});
    document.getElementById("fs-title").textContent = t("fs.pick_title");
    dialog.showModal();
  });
  document.getElementById("fs-close").addEventListener("click", () => dialog.close());
  dialog.addEventListener("click", (event) => {
    if (event.target === event.currentTarget) dialog.close();
  });
  document.getElementById("fs-home").addEventListener("click", () => fsNavigate(null).catch(() => {}));
  document.getElementById("fs-up").addEventListener("click", () => {
    if (fsState.parent) fsNavigate(fsState.parent).catch(() => {});
  });
  const hiddenButton = document.getElementById("fs-hidden");
  if (hiddenButton) {
    const syncHidden = () => hiddenButton.setAttribute("aria-pressed", fsState.showHidden ? "true" : "false");
    syncHidden();
    hiddenButton.addEventListener("click", () => {
      fsState.showHidden = !fsState.showHidden;
      try { window.localStorage.setItem("session-trail.fsHidden", fsState.showHidden ? "1" : "0"); } catch (error) { /* 隐私模式 */ }
      syncHidden();
      fsNavigate(fsState.path).catch(() => {});
    });
  }
  const currentInput = document.getElementById("fs-current");
  if (currentInput) {
    // 地址栏可手输：Enter 导航；~ 与相对路径由服务端归一化
    currentInput.addEventListener("keydown", (event) => {
      if (event.key !== "Enter") return;
      event.preventDefault();
      const target = currentInput.value.trim();
      if (!target || target === fsState.path) return;
      fsNavigate(target).catch(() => {});
    });
  }
  document.getElementById("fs-choose").addEventListener("click", () => {
    if (fsState.path) {
      const workdirInput = document.getElementById("chat-workdir");
      workdirInput.value = fsState.path;
      // 程序赋值不触发 change：手动派发，目录感知面板（其他 agent 历史提示）才会出现
      workdirInput.dispatchEvent(new Event("change", { bubbles: true }));
    }
    dialog.close();
  });
}

// 用户是否停在消息流底部附近（80px 阈值）：流式期间上翻查看历史时不再被拽回底部
function chatNearBottom() {
  const container = document.getElementById("chat-messages");
  if (!container) return true;
  return container.scrollHeight - container.scrollTop - container.clientHeight < 80;
}

function appendStreamingBubble() {
  const container = document.getElementById("chat-messages");
  const agent = chatState.activeThread ? chatState.activeThread.source : chatState.selectedAgent;
  const bubble = makeMessageNode("assistant", "", { streaming: true, agent });
  container.append(bubble);
  if (chatNearBottom()) container.scrollTop = container.scrollHeight;
  return bubble;
}

function showTypingIndicator() {
  const container = document.getElementById("chat-messages");
  removeTypingIndicator();
  const node = element("div", "chat-typing");
  const dots = element("span", "chat-typing-dots");
  dots.append(element("i"), element("i"), element("i"));
  node.append(dots, element("span", "", t("chat.thinking")));
  container.append(node);
  if (chatNearBottom()) container.scrollTop = container.scrollHeight;
}

function removeTypingIndicator() {
  const old = document.querySelector(".chat-typing");
  if (old) old.remove();
}

// 打字机渐显：一次性到达的大段文本（如 kimi 整条消息）按帧推进渲染，
// token 级增量（claude/codex）则天然近实时。
function startReveal(body) {
  if (body.dataset.revealing === "1") return;
  body.dataset.revealing = "1";
  const container = document.getElementById("chat-messages");
  const step = () => {
    const current = body.dataset.raw || "";
    let shown = Number(body.dataset.shown || 0);
    shown = Math.min(shown + 14, current.length);
    body.dataset.shown = String(shown);
    body.innerHTML = markdownToHtml(current.slice(0, shown));
    if (chatNearBottom()) container.scrollTop = container.scrollHeight;
    if (shown < current.length) {
      requestAnimationFrame(step);
    } else {
      body.dataset.revealing = "0";
    }
  };
  requestAnimationFrame(step);
}

const STEP_STATUS_ICONS = Object.freeze({
  pending: "○",
  in_progress: "◐",
  completed: "✓",
  failed: "✗",
});

// 旧历史消息没有 blocks_json 时，用 thinking + text 合成有序块，渲染路径统一
function normalizeMessageBlocks(item) {
  if (Array.isArray(item.blocks) && item.blocks.length) {
    return item.blocks;
  }
  const blocks = [];
  if (item.thinking) blocks.push({ type: "thought", text: item.thinking });
  if (item.text) blocks.push({ type: "text", text: item.text });
  return blocks;
}

// 与后端 _record_block 同构：系统事件（审批超时/流停滞提示）落为独立块
function systemNoteText(blk) {
  if (blk && blk.code) {
    const key = `chat.system.${blk.code}`;
    const translated = t(key, blk.code === "stream_stall"
      ? { n: String(blk.n || "") }
      : { title: blk.title || "" });
    if (translated !== key) return translated;
  }
  return (blk && blk.text) || "";
}

// 与后端 _TurnBase._record_block 同构：按时间顺序累加思考/工具/正文块
function appendStreamBlock(blocks, event) {
  if (event.type === "system") {
    blocks.push({ type: "system", code: event.code || null, title: event.title || null, n: event.n || null, text: event.text || "" });
    return;
  }
  if (event.type === "thought" && event.text) {
    const last = blocks[blocks.length - 1];
    if (last && last.type === "thought") last.text += event.text;
    else blocks.push({ type: "thought", text: event.text });
    return;
  }
  if (event.type === "tool" && event.tool) {
    const tool = event.tool;
    const callId = String(tool.toolCallId || "");
    const existing = callId
      ? blocks.find((blk) => blk.type === "tool" && blk.toolCallId === callId)
      : null;
    if (existing) {
      if (tool.title) existing.title = String(tool.title);
      if (tool.kind) existing.kind = String(tool.kind);
      if (tool.status) existing.status = String(tool.status);
    } else {
      blocks.push({
        type: "tool",
        toolCallId: callId,
        title: String(tool.title || ""),
        kind: String(tool.kind || ""),
        status: String(tool.status || "pending"),
      });
    }
    return;
  }
  if (event.type === "text" && event.text) {
    const last = blocks[blocks.length - 1];
    if (last && last.type === "text") {
      if (event.replace) last.text = event.text;
      else if (event.delta) last.text += event.text;
      else last.text += `\n\n${event.text}`;
    } else {
      blocks.push({ type: "text", text: event.text });
    }
  }
}

// 将连续的思考/工具块折叠成一组，与正文块按真实时间顺序交错排列
function groupChronologicalBlocks(blocks) {
  const groups = [];
  for (const blk of blocks || []) {
    if (blk.type === "text") {
      if (!blk.text) continue;
      groups.push({ kind: "text", text: blk.text });
    } else if (blk.type === "system") {
      groups.push({ kind: "system", blk });
    } else if (blk.type === "thought" || blk.type === "tool") {
      if (blk.type === "thought" && !blk.text) continue;
      const last = groups[groups.length - 1];
      if (last && last.kind === "process") last.items.push(blk);
      else groups.push({ kind: "process", items: [blk] });
    }
  }
  return groups;
}

function formatProcessSummary(items, running) {
  const hasThought = items.some((item) => item.type === "thought" && item.text);
  const toolCount = items.filter((item) => item.type === "tool").length;
  if (hasThought && toolCount > 0) {
    return t(running ? "chat.process_both_running" : "chat.process_both_done", { n: String(toolCount) });
  }
  if (toolCount > 0) {
    return t(running ? "chat.process_tools_running" : "chat.process_tools_done", { n: String(toolCount) });
  }
  return t(running ? "chat.thought_running" : "chat.thought_done");
}

function patchProcessBody(body, items) {
  // 按位置增量更新过程块内部条目（思考文本 / 工具状态行），避免整块重建导致选中失焦
  while (body.children.length > items.length) {
    body.lastElementChild.remove();
  }
  items.forEach((item, idx) => {
    const existing = body.children[idx];
    if (item.type === "thought") {
      if (existing && existing.classList.contains("chat-thought-body")) {
        if (existing.textContent !== item.text) existing.textContent = item.text;
      } else {
        const node = element("div", "chat-thought-body", item.text);
        if (existing) body.replaceChild(node, existing);
        else body.append(node);
      }
    } else if (item.type === "tool") {
      const iconText = STEP_STATUS_ICONS[item.status] || "·";
      const iconClass = `chat-step-icon status-${item.status || "pending"}`;
      const titleText = item.title || item.kind || t("chat.step_tool");
      if (existing && existing.classList.contains("chat-step")) {
        if (item.toolCallId) existing.dataset.callId = String(item.toolCallId);
        const iconEl = existing.children[0];
        const titleEl = existing.children[1];
        if (iconEl) {
          if (iconEl.className !== iconClass) iconEl.className = iconClass;
          if (iconEl.textContent !== iconText) iconEl.textContent = iconText;
        }
        if (titleEl && titleEl.textContent !== titleText) titleEl.textContent = titleText;
      } else {
        const row = element("div", "chat-step");
        if (item.toolCallId) row.dataset.callId = String(item.toolCallId);
        row.append(
          element("span", iconClass, iconText),
          element("span", "chat-step-title", titleText),
        );
        if (existing) body.replaceChild(row, existing);
        else body.append(row);
      }
    }
  });
}

function buildGroupNode(group, index, running) {
  if (group.kind === "system") {
    return buildSystemNoteNode(group.blk, index);
  }
  if (group.kind === "process") {
    const details = document.createElement("details");
    details.className = "chat-process";
    details.dataset.groupKind = "process";
    details.dataset.groupIdx = String(index);
    details.dataset.running = running ? "1" : "0";
    details.open = running;
    details.append(element("summary", "", formatProcessSummary(group.items, running)));
    const body = element("div", "chat-process-body");
    patchProcessBody(body, group.items);
    details.append(body);
    return details;
  }
  const md = element("div", `md-body${running ? " is-streaming-tail" : ""}`);
  md.dataset.groupKind = "text";
  md.dataset.groupIdx = String(index);
  md.dataset.raw = group.text;
  md.innerHTML = markdownToHtml(group.text);
  return md;
}

function buildSystemNoteNode(blk, index) {
  const note = element("div", "chat-system-note", systemNoteText(blk));
  note.dataset.groupKind = "system";
  note.dataset.groupIdx = String(index);
  return note;
}

function renderBlocksInto(blocksHost, blocks, { streaming = false } = {}) {
  const groups = groupChronologicalBlocks(blocks);
  while (blocksHost.children.length > groups.length) {
    blocksHost.lastElementChild.remove();
  }
  groups.forEach((group, index) => {
    const isLast = index === groups.length - 1;
    const running = streaming && isLast;
    const existing = blocksHost.children[index];
    if (existing && existing.dataset.groupKind === group.kind) {
      existing.dataset.groupIdx = String(index);
      if (group.kind === "process") {
        const wasRunning = existing.dataset.running === "1";
        existing.dataset.running = running ? "1" : "0";
        if (wasRunning && !running) {
          existing.open = false; // 刚从活跃尾块落定：自动折叠一次，此后保留用户手工展开状态
        }
        const summary = existing.querySelector("summary");
        const nextSummary = formatProcessSummary(group.items, running);
        if (summary && summary.textContent !== nextSummary) summary.textContent = nextSummary;
        const body = existing.querySelector(".chat-process-body");
        if (body) patchProcessBody(body, group.items);
      } else if (group.kind === "text") {
        existing.classList.toggle("is-streaming-tail", running);
        // 仅当该正文块文本发生变化时重算 Markdown，前序已落定段落 DOM 引用保持不变（可选中复制）
        if (existing.dataset.raw !== group.text) {
          existing.dataset.raw = group.text;
          existing.innerHTML = markdownToHtml(group.text);
        }
      } else if (group.kind === "system") {
        const next = systemNoteText(group.blk);
        if (existing.textContent !== next) existing.textContent = next;
      }
    } else {
      const node = buildGroupNode(group, index, running);
      if (existing) blocksHost.replaceChild(node, existing);
      else blocksHost.append(node);
    }
  });
}

function makeAssistantBlocksNode(blocks, { streaming = false, agent = null, showMeta = true, ts = "", durationMs = null } = {}) {
  const node = element("div", `chat-msg role-assistant${streaming ? " is-streaming" : ""}`);
  if (agent && showMeta) {
    const meta = element("div", "chat-msg-meta");
    meta.append(makeToolMark(agent));
    node.append(meta);
  }
  const blocksHost = element("div", "chat-msg-blocks");
  renderBlocksInto(blocksHost, blocks, { streaming });
  node.append(blocksHost);
  if (!streaming && ts) node.append(makeMsgTimeLine("assistant", ts, durationMs));
  return node;
}

// 流式事件按线程路由：累计进该线程的 stream.blocks 缓冲，只有"正在查看这个线程"
// 才写 DOM。切到别的线程时其他线程的回合照跑，切回来由 selectThread 用缓冲恢复。
function handleChatEvent(threadId, event) {
  const stream = chatState.streams[threadId];
  if (!stream) return;
  if (!Array.isArray(stream.blocks)) stream.blocks = [];
  const displayed = chatState.activeThreadId === threadId;
  const container = document.getElementById("chat-messages");
  if (displayed) removeTypingIndicator();
  if (event.type === "title" && event.text) {
    if (displayed) document.getElementById("chat-title").textContent = event.text;
    loadChatThreads().catch(() => {});
    return;
  }
  if (event.type === "system") {
    appendStreamBlock(stream.blocks, event);
    if (!displayed) {
      showToast(systemNoteText(event));
      return;
    }
    const bubble = container.querySelector(".chat-msg.is-streaming:last-of-type");
    if (bubble) {
      const blocksHost = bubble.querySelector(".chat-msg-blocks");
      if (blocksHost) renderBlocksInto(blocksHost, stream.blocks, { streaming: true });
    } else {
      const note = element("div", "chat-system-note", systemNoteText(event));
      container.append(note);
    }
    if (chatNearBottom()) container.scrollTop = container.scrollHeight;
    return;
  }
  if (event.type === "thought" || event.type === "tool" || event.type === "text") {
    if (event.type === "thought" && event.text) stream.thinking += event.text;
    if (event.type === "text" && event.text) {
      if (event.replace) {
        const boundary = stream.text.lastIndexOf("\n\n");
        stream.text = boundary >= 0 ? stream.text.slice(0, boundary + 2) + event.text : event.text;
      } else if (event.delta && stream.text) {
        stream.text += event.text;
      } else {
        stream.text += (stream.text ? "\n\n" : "") + event.text;
      }
    }
    appendStreamBlock(stream.blocks, event);
    if (!displayed) return;
    let bubble = container.querySelector(".chat-msg.is-streaming:last-of-type");
    if (!bubble) {
      const thread = chatState.threads.find((item) => item.id === threadId);
      bubble = makeAssistantBlocksNode(stream.blocks, {
        streaming: true,
        agent: thread ? thread.source : null,
      });
      container.append(bubble);
    } else {
      const blocksHost = bubble.querySelector(".chat-msg-blocks");
      renderBlocksInto(blocksHost, stream.blocks, { streaming: true });
    }
    if (chatNearBottom()) container.scrollTop = container.scrollHeight;
    return;
  }
  if (event.type === "error") {
    if (displayed) {
      const bubble = container.querySelector(".chat-msg.is-streaming:last-of-type");
      if (bubble) {
        bubble.classList.remove("is-streaming");
        const blocksHost = bubble.querySelector(".chat-msg-blocks");
        if (blocksHost) renderBlocksInto(blocksHost, stream.blocks, { streaming: false });
      }
      const note = element("div", "chat-error", event.text || t("chat.agent_error"));
      container.append(note);
      if (chatNearBottom()) container.scrollTop = container.scrollHeight;
    } else {
      showToast(event.text || t("chat.agent_error"));
    }
  }
  if (event.type === "done") {
    if (displayed) {
      const bubble = container.querySelector(".chat-msg.is-streaming:last-of-type");
      if (bubble) {
        bubble.classList.remove("is-streaming");
        const blocksHost = bubble.querySelector(".chat-msg-blocks");
        if (blocksHost) renderBlocksInto(blocksHost, stream.blocks, { streaming: false });
      }
    }
  }
}

// 输入区状态跟随"正在查看的线程"：它在跑就原位切到停止，否则显示发送
function syncComposerState() {
  const stream = chatState.streams[chatState.activeThreadId];
  const sendBtn = document.getElementById("chat-send");
  const stopBtn = document.getElementById("chat-stop");
  sendBtn.disabled = !!stream;
  sendBtn.hidden = !!stream;
  stopBtn.hidden = !stream;
}

async function sendPrompt() {
  const input = document.getElementById("chat-input");
  const prompt = input.value.trim();
  if ((!prompt && !chatState.attachments.length) || chatState.streams[chatState.activeThreadId]) return;
  // AionUI 式直达：不先建线程，直接输入即开聊（按当前选中 Agent 创建）。
  if (!chatState.activeThreadId) {
    const thread = await createThread();
    if (!thread) return;
  }
  const threadId = chatState.activeThreadId;
  chatState.streams[threadId] = { taskId: null, abort: null, cancelTimer: null, text: "", thinking: "", blocks: [] };
  syncComposerState();
  chatState.thoughtNode = null;
  chatState.stepsNode = null;
  // 附件负载：路径引用直传；内容上传读为 base64。读失败（如拖入的文件夹）就退回可发送状态。
  const attachmentsPayload = [];
  try {
    for (const att of chatState.attachments) {
      if (att.kind === "path") {
        attachmentsPayload.push({ kind: "path", name: att.name, path: att.path });
      } else {
        attachmentsPayload.push(await readUploadAttachment(att));
      }
    }
  } catch (error) {
    delete chatState.streams[threadId];
    syncComposerState();
    showToast(t("chat.attachment_failed"));
    return;
  }
  const bubble = makeMessageNode("user", markdownToHtml(prompt), {
    ts: new Date().toISOString(),
  });
  renderMessageAttachments(bubble, attachmentsPayload.map((item) => ({ ...item, kind: item.kind })), { previewByUrl: false });
  const container = document.getElementById("chat-messages");
  container.append(bubble);
  container.scrollTop = container.scrollHeight;
  input.value = "";
  chatState.attachments = [];
  renderAttachList();
  showTypingIndicator();
  startApprovalPolling(threadId);
  try {
    const result = await api("/api/chat/send", {
      method: "POST",
      body: JSON.stringify({
        thread_id: threadId,
        prompt,
        attachments: attachmentsPayload.length ? attachmentsPayload : undefined,
      }),
    });
    chatState.streams[threadId].taskId = result.task_id;
  } catch (error) {
    delete chatState.streams[threadId];
    syncComposerState();
    removeTypingIndicator();
    stopApprovalPolling(threadId);
    const message = error.payload?.message ? tb(error.payload.message) : t("chat.send_failed");
    container.append(element("div", "chat-error", message));
    return;
  }
  await consumeTaskStream(threadId);
}

// SSE 事件流消费（sendPrompt 与消息"重新生成"共用），按线程路由渲染
async function consumeTaskStream(threadId) {
  const stream = chatState.streams[threadId];
  if (!stream) return;
  const abort = new AbortController();
  stream.abort = abort;
  syncComposerState();
  try {
    const response = await fetch(`/api/chat/stream?task=${encodeURIComponent(stream.taskId)}`, {
      headers: { "X-Session-Trail-Key": apiKey },
      signal: abort.signal,
    });
    if (!response.ok || !response.body) {
      throw new Error(`HTTP ${response.status}`);
    }
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      const chunks = buffer.split("\n\n");
      buffer = chunks.pop();
      for (const chunk of chunks) {
        const line = chunk.split("\n").find((item) => item.startsWith("data: "));
        if (!line) continue;
        try {
          handleChatEvent(threadId, JSON.parse(line.slice(6)));
        } catch (error) { /* 事件行不完整时忽略 */ }
      }
    }
  } catch (error) {
    if (!abort.signal.aborted && chatState.activeThreadId === threadId) {
      document.getElementById("chat-messages").append(element("div", "chat-error", t("chat.stream_failed")));
    }
  } finally {
    if (stream.cancelTimer) {
      clearTimeout(stream.cancelTimer);
      stream.cancelTimer = null;
    }
    delete chatState.streams[threadId];
    syncComposerState();
    stopApprovalPolling(threadId);
    // 该线程正在看：清打字指示并重拉持久化历史；没在看就等下次打开时从 store 读
    if (chatState.activeThreadId === threadId) {
      removeTypingIndicator();
      chatState.thoughtNode = null;
      chatState.stepsNode = null;
      selectThread(threadId).catch(() => {});
    }
    loadChatThreads().catch(() => {});
  }
}

async function stopChat() {
  const tid = chatState.activeThreadId;
  const stream = chatState.streams[tid];
  if (!stream) return;
  try {
    await api("/api/chat/cancel", { method: "POST", body: JSON.stringify({ task_id: stream.taskId }) });
    showToast(t("chat.stop_sent"));
    // 不立刻 abort() 抢跑：等后端落盘半截回复并自然推送 done 关闭流，
    // 仅在 4 秒后流仍未关闭时强制 abort 兜底，避免把刚看到的内容刷没。
    if (!stream.cancelTimer) {
      stream.cancelTimer = setTimeout(() => {
        if (chatState.streams[tid] === stream && stream.abort) stream.abort.abort();
      }, 4000);
    }
  } catch (error) {
    showToast(t("chat.stop_failed"));
    if (stream.abort) stream.abort.abort();
  }
}

// ---- 工具审批（ACP request_permission）----

// 审批轮询按线程独立进行（多线程并发跑时各自的 request_permission 互不干扰）；
// 卡片只在"正在查看该线程"时渲染，避免别的线程的审批卡进当前视图。
function startApprovalPolling(threadId) {
  stopApprovalPolling(threadId);
  const poll = async () => {
    let result;
    try {
      result = await api(`/api/chat/approvals?thread_id=${encodeURIComponent(threadId)}`);
    } catch (error) {
      return;
    }
    if (chatState.activeThreadId === threadId) renderApprovals(result.approvals || []);
  };
  poll().catch(() => {});
  chatState.approvalTimers[threadId] = setInterval(() => poll().catch(() => {}), 2000);
}

function stopApprovalPolling(threadId) {
  if (threadId === undefined) {
    for (const id of Object.keys(chatState.approvalTimers)) stopApprovalPolling(id);
    return;
  }
  if (chatState.approvalTimers[threadId]) {
    clearInterval(chatState.approvalTimers[threadId]);
    delete chatState.approvalTimers[threadId];
  }
  if (chatState.activeThreadId === threadId) renderApprovals([]);
}

function renderApprovals(approvals) {
  const container = document.getElementById("chat-approvals");
  if (!container) return;
  const existing = new Set(
    [...container.children].map((node) => node.dataset.approvalId),
  );
  for (const approval of approvals) {
    if (existing.has(approval.id)) {
      existing.delete(approval.id);
      continue;
    }
    const card = element("div", "chat-approval");
    card.dataset.approvalId = approval.id;
    const head = element("div", "chat-approval-head");
    head.append(
      element("span", "chat-approval-title", `${t("chat.approval_title")}: ${approval.title}`),
    );
    const actions = element("div", "chat-approval-actions");
    for (const option of approval.options || []) {
      const button = element(
        "button",
        `button ${option.kind && option.kind.startsWith("allow") ? "button-accent" : "button-danger"} chat-approval-button`,
        option.name || option.optionId,
      );
      button.type = "button";
      button.addEventListener("click", async () => {
        button.disabled = true;
        try {
          await api("/api/chat/approvals/decision", {
            method: "POST",
            body: JSON.stringify({ id: approval.id, option_id: option.optionId }),
          });
          card.remove();
          // 侧栏角标即时同步：挂起计数减一（下一轮 threads 拉取会以服务端为准校正）
          const activeThread = chatState.threads.find(
            (item) => item.id === chatState.activeThreadId,
          );
          if (activeThread && (activeThread.approvals_pending ?? 0) > 0) {
            activeThread.approvals_pending -= 1;
            if (activeThread.approvals_pending <= 0) delete activeThread.approvals_pending;
            renderThreadList();
          }
        } catch (error) {
          button.disabled = false;
          showToast(t("chat.approval_failed"));
        }
      });
      actions.append(button);
    }
    card.append(head, actions);
    container.append(card);
    container.scrollIntoView({ block: "nearest" });
  }
  // 已消失（被处理/超时）的卡片移除
  for (const node of [...container.children]) {
    if (existing.has(node.dataset.approvalId)) node.remove();
  }
}

// 部分 agent 的选项名冗长（如 CodeBuddy 的 "Local Environment"）：
// 显示时缩短，实际 value 不动（选择仍发原值）。
const SHORT_OPTION_NAMES = Object.freeze({
  "local environment": "Local",
  "sandbox environment": "Sandbox",
  "cloud environment": "Cloud",
  "k3.1 pro highspeed 2x usage cost": "K3.1 Pro HS",
  "k2.7 code highspeed": "K2.7 Code HS",
});

function shortOptionName(name) {
  if (!name) return name;
  return SHORT_OPTION_NAMES[name.trim().toLowerCase()] || name;
}

// ---- 线程/起始页配置选择器（完全通用：agent 返回什么 configOptions
// 就渲染什么，用 agent 自己的命名——对每个 agent 同等看待）----

function renderConfigChips(options, thread) {
  const wrapper = document.getElementById("chat-config");
  if (!wrapper) return;
  wrapper.replaceChildren();
  let visible = false;
  const threadValues = thread ? thread.config || {} : null;
  for (const option of options || []) {
    if (option.type && option.type !== "select") continue;
    const choices = option.options || [];
    const stored = threadValues ? threadValues[option.id] : chatState.startSettings[option.id];
    const current = option.currentValue || stored || "";
    if (!choices.length && !current) continue;
    visible = true;
    wrapper.append(buildConfigChip(option, choices, current, thread));
  }
  wrapper.hidden = !visible;
}

// 配置 chip 自定义弹层（同"换 Agent"菜单）：点击展开、点选生效——
// 原生 select 的点击行为反复出怪毛病，统一弃用。
function buildConfigChip(option, choices, current, thread) {
  const wrap = element("div", "config-chip-custom");
  const button = element("button", "config-chip-button");
  button.type = "button";
  const menu = element("div", "config-chip-menu");
  menu.hidden = true;

  const labelOf = (value) => {
    if (!value) return t("chat.config_auto");
    const match = choices.find((choice) => choice.value === value);
    if (!match) return value;
    return shortOptionName(match.name || match.value);
  };
  const syncButton = (value) => {
    button.textContent = `${labelOf(value)} ▾`;
    button.title = option.name || option.id;
  };
  const markActive = (value) => {
    for (const item of menu.querySelectorAll(".config-chip-item")) {
      item.classList.toggle("is-active", item.dataset.value === value);
    }
  };
  const apply = (value) => {
    menu.hidden = true;
    syncButton(value);
    markActive(value);
    if (thread) {
      api("/api/chat/settings", {
        method: "POST",
        body: JSON.stringify({ thread_id: thread.id, settings: { [option.id]: value } }),
      }).then(() => showToast(t("chat.config_applied"))).catch((error) => {
        showToast(error.payload?.message ? tb(error.payload.message) : t("chat.config_failed"));
      });
    } else {
      chatState.startSettings[option.id] = value;
    }
  };

  // "自动"= 不覆盖，用 agent 自己的默认；置顶。
  const autoItem = element("button", "config-chip-item");
  autoItem.type = "button";
  autoItem.dataset.value = "";
  autoItem.textContent = t("chat.config_auto");
  autoItem.addEventListener("click", () => apply(""));
  menu.append(autoItem);
  for (const choice of choices) {
    const item = element("button", "config-chip-item");
    item.type = "button";
    item.dataset.value = choice.value;
    item.textContent = shortOptionName(choice.name || choice.value);
    item.title = choice.name || choice.value;
    item.addEventListener("click", () => apply(choice.value));
    menu.append(item);
  }
  button.onclick = () => {
    markActive(current);
    menu.hidden = !menu.hidden;
  };
  syncButton(current);
  if (!choices.length) button.disabled = true;  // 只读型选项（无候选）
  wrap.append(button, menu);
  return wrap;
}

async function loadThreadConfig(thread) {
  let options = [];
  try {
    const result = await api(`/api/chat/config?thread_id=${encodeURIComponent(thread.id)}`);
    options = result.configOptions || [];
  } catch (error) {
    options = [];
  }
  renderConfigChips(options, thread);
}

async function loadStartConfig() {
  const source = chatState.selectedAgent;
  if (!source) {
    renderConfigChips([], null);
    return;
  }
  let options = chatState.configCache[source];
  if (!options || !options.length) {
    // 首次选中：后端后台预建 ACP 会话（1~3 秒），轮询到配置就绪即渲染。
    const agent = chatState.agents.find((item) => item.source === source);
    for (let attempt = 0; attempt < 6; attempt++) {
      try {
        const result = await api(`/api/chat/config-defaults?source=${encodeURIComponent(source)}`);
        options = result.configOptions || [];
      } catch (error) {
        options = [];
      }
      if (options.length) {
        chatState.configCache[source] = options;
        break;
      }
      if (!(agent && agent.acp)) break;
      await new Promise((resolve) => setTimeout(resolve, 1000));
    }
    // 预建仍在进行：稍后补渲染一次（用户没切走才生效）。
    if (!options.length && agent && agent.acp) {
      setTimeout(() => {
        if (chatState.selectedAgent === source && !chatState.activeThreadId) {
          loadStartConfig().catch(() => {});
        }
      }, 2500);
    }
  }
  if (chatState.selectedAgent === source) {
    renderConfigChips(options || [], null);
    // 缓存命中也触发一次后台刷新：agent 升级（configOptions 变化）后自发更新。
    api(`/api/chat/config-refresh?source=${encodeURIComponent(source)}`).catch(() => {});
    setTimeout(() => {
      if (chatState.selectedAgent !== source || chatState.activeThreadId) return;
      api(`/api/chat/config-defaults?source=${encodeURIComponent(source)}`)
        .then((result) => {
          const fresh = result.configOptions || [];
          if (fresh.length && JSON.stringify(fresh) !== JSON.stringify(options)) {
            chatState.configCache[source] = fresh;
            renderConfigChips(fresh, null);
          }
        })
        .catch(() => {});
    }, 3500);
  }
}

function showError(message) {
  const banner = document.getElementById("error-banner");
  banner.textContent = message;
  banner.hidden = false;
}

function showToast(message) {
  const toast = document.getElementById("toast");
  clearTimeout(toastTimer);
  toast.textContent = message;
  toast.hidden = false;
  toastTimer = setTimeout(() => { toast.hidden = true; }, 4500);
}

function bindControls() {
  for (const tab of document.querySelectorAll(".view-tab")) {
    tab.addEventListener("click", () => switchView(tab.dataset.view));
  }
  bindGlobalSearch();
  document.getElementById("chat-new").addEventListener("click", () => {
    setChatMode("start");
    document.getElementById("chat-input").focus();
  });
  document.getElementById("chat-send").addEventListener("click", sendPrompt);
  document.getElementById("chat-stop").addEventListener("click", stopChat);
  document.getElementById("workdir-toggle").addEventListener("click", () => {
    chatState.workdirExpanded = !chatState.workdirExpanded;
    document.getElementById("workdir-row").hidden = !chatState.workdirExpanded;
    if (!chatState.workdirExpanded) document.getElementById("chat-workdir").value = "";
    else document.getElementById("chat-workdir").focus();
    checkWorkdirHistory().catch(() => {});
  });
  document.getElementById("chat-workdir").addEventListener("change", () => {
    checkWorkdirHistory().catch(() => {});
  });
  document.getElementById("chat-input").addEventListener("keydown", (event) => {
    // 输入法组合中的回车（选词确认）不算发送；keyCode 229 兜底 Safari 的 isComposing 时序差
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
      event.preventDefault();
      sendPrompt();
    }
  });
  // 附件：+ 按钮走服务端文件浏览器（零拷贝路径引用）；文件输入/粘贴走内容上传。
  document.getElementById("chat-attach").addEventListener("click", () => {
    openFsDialog("file", (entry) => addPathAttachment(entry.path, entry.name));
  });
  const fileInput = document.getElementById("chat-file-input");
  fileInput.addEventListener("change", () => {
    addContentAttachments([...fileInput.files]);
    fileInput.value = "";
  });
  const input = document.getElementById("chat-input");
  input.addEventListener("paste", (event) => {
    const files = [...(event.clipboardData?.files || [])];
    if (files.length) {
      event.preventDefault();
      addContentAttachments(files);
    }
  });
  // 拖拽：整块聊天区（起始页、消息流、输入框）都是投放区。文档级接管是因为文件落在
  // 投放区外时 WebView 会默认导航到 file://，整个界面被文件内容替换掉。
  const chatArea = document.getElementById("chat-area");
  let dragDepth = 0;
  const isFileDrag = (event) => {
    const list = Array.from(event.dataTransfer?.types || []);
    return list.includes("Files") || list.includes("text/uri-list");
  };
  const setDragActive = (active) => chatArea.classList.toggle("is-file-dragover", active);
  const resetFileDrag = () => {
    dragDepth = 0;
    setDragActive(false);
  };
  document.addEventListener("dragenter", (event) => {
    if (!isFileDrag(event)) return;
    dragDepth += 1;
    setDragActive(chatArea.contains(event.target));
  });
  document.addEventListener("dragover", (event) => {
    if (!isFileDrag(event)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
    setDragActive(chatArea.contains(event.target));
  });
  document.addEventListener("dragleave", (event) => {
    if (!isFileDrag(event)) return;
    dragDepth = event.relatedTarget ? dragDepth - 1 : 0;
    if (dragDepth <= 0) resetFileDrag();
  });
  document.addEventListener("drop", (event) => {
    if (!isFileDrag(event)) return;
    event.preventDefault();
    resetFileDrag();
    if (chatArea.contains(event.target)) addDroppedItems(collectDroppedItems(event.dataTransfer));
  });
  // 拖拽进行中不会有普通 mousemove，所以它一到就说明拖拽已经结束：兜底清高亮
  document.addEventListener("mousemove", () => { if (dragDepth) resetFileDrag(); });
  // 托盘原生桥在 drop / 离开窗口时调用：WebKitGTK 在时序竞争下不给页面 drop 事件（见 tray/app.py）
  window.sessionTrailDragReset = resetFileDrag;
  bindFsDialog();
  document.getElementById("handoff-close").addEventListener("click", () => {
    document.getElementById("handoff-dialog").close();
  });
  document.getElementById("handoff-dialog").addEventListener("click", (event) => {
    if (event.target === event.currentTarget) event.currentTarget.close();
  });
  document.getElementById("handoff-create").addEventListener("click", createHandoff);
  // Esc 关闭打开中的动作菜单（并复位 aria-expanded）
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    const open = document.querySelectorAll(".session-action-menu:not([hidden])");
    closeThreadMenu();
    if (!open.length) return;
    for (const menu of open) menu.hidden = true;
    for (const button of document.querySelectorAll('[aria-haspopup="menu"]')) {
      button.setAttribute("aria-expanded", "false");
    }
  });
  document.addEventListener("click", () => closeThreadMenu());
  document.addEventListener("contextmenu", () => closeThreadMenu());
  window.addEventListener("resize", () => closeThreadMenu());
  document.addEventListener("scroll", () => closeThreadMenu(), true);
  document.addEventListener("click", (event) => {
    for (const menu of document.querySelectorAll(".config-chip-menu, .agent-switch-menu")) {
      if (menu.hidden) continue;
      const host = menu.closest(".config-chip-custom, #chat-agent-switch");
      if (!host || !host.contains(event.target)) menu.hidden = true;
    }
    for (const menu of document.querySelectorAll(".session-action-menu")) {
      if (menu.hidden) continue;
      const host = menu.closest(".session-card, .session-child-wrap");
      if (!host || !host.contains(event.target)) menu.hidden = true;
    }
  });
  const fileDialog = document.getElementById("file-dialog");
  if (fileDialog) {
    document.getElementById("file-dialog-close").addEventListener("click", () => fileDialog.close());
    fileDialog.addEventListener("click", (event) => {
      if (event.target === event.currentTarget) fileDialog.close();
    });
  }
  const modeBrief = document.getElementById("handoff-mode-brief");
  const modeView = document.getElementById("handoff-mode-view");
  if (modeBrief) modeBrief.addEventListener("click", () => setHandoffMode("brief"));
  if (modeView) modeView.addEventListener("click", () => setHandoffMode("view"));
  document.querySelectorAll("[data-period]").forEach((button) => {
    button.addEventListener("click", () => {
      state.period = button.dataset.period;
      document.querySelectorAll("[data-period]").forEach((item) => {
        item.setAttribute("aria-pressed", String(item === button));
      });
      loadTimeline();
    });
  });
  document.getElementById("source-filter").addEventListener("change", (event) => {
    state.source = event.target.value;
    loadTimeline();
  });
  document.getElementById("project-filter").addEventListener("change", (event) => {
    state.workdir = event.target.value;
    loadTimeline();
  });
  document.getElementById("group-filter").addEventListener("change", (event) => {
    state.group = event.target.value;
    loadTimeline();
  });
  document.getElementById("text-filter").addEventListener("input", (event) => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      state.query = event.target.value.trim();
      loadTimeline();
    }, 250);
  });
  const threadSearch = document.getElementById("thread-search");
  if (threadSearch) {
    threadSearch.addEventListener("input", (event) => {
      chatState.threadQuery = event.target.value;
      renderThreadList();
    });
  }
  const hiddenPanel = document.getElementById("hidden-panel");
  if (hiddenPanel) {
    hiddenPanel.addEventListener("toggle", () => {
      if (hiddenPanel.open) loadHiddenSessions().catch(() => {});
    });
  }
  const threadArchivePanel = document.getElementById("thread-archive-panel");
  if (threadArchivePanel) {
    threadArchivePanel.addEventListener("toggle", () => {
      if (threadArchivePanel.open) loadArchivedThreads().catch(() => {});
    });
  }
  document.getElementById("segment-toggle").addEventListener("change", (event) => {
    state.collapse = event.target.checked;
    renderTimeline();
  });
  document.getElementById("clear-filters").addEventListener("click", () => {
    state.period = "all";
    state.source = "";
    state.workdir = "";
    state.query = "";
    state.group = "";
    document.getElementById("source-filter").value = "";
    document.getElementById("project-filter").value = "";
    document.getElementById("group-filter").value = "";
    document.getElementById("text-filter").value = "";
    document.querySelectorAll("[data-period]").forEach((button) => {
      button.setAttribute("aria-pressed", String(button.dataset.period === "all"));
    });
    loadTimeline();
  });
  document.getElementById("refresh-button").addEventListener("click", async () => {
    const button = document.getElementById("refresh-button");
    button.disabled = true;
    button.classList.add("is-refreshing");
    try {
      await api("/api/refresh", { method: "POST" });
      await Promise.all([loadStatus(), loadFilterOptions(), loadTimeline({ quiet: true })]);
      showToast(t("toast.refreshed"));
    } catch (error) {
      showToast(t("toast.refresh_failed"));
    } finally {
      button.disabled = false;
      button.classList.remove("is-refreshing");
    }
  });
  document.getElementById("close-dialog").addEventListener("click", () => {
    document.getElementById("session-dialog").close();
  });
  const detailRename = document.getElementById("detail-rename");
  if (detailRename) {
    detailRename.addEventListener("click", () => {
      if (state.activeSession) openSessionRename(state.activeSession);
    });
  }
  const renameDialog = document.getElementById("session-rename-dialog");
  if (renameDialog) {
    document.getElementById("session-rename-close").addEventListener("click", () => renameDialog.close());
    renameDialog.addEventListener("click", (event) => {
      if (event.target === event.currentTarget) renameDialog.close();
    });
    document.getElementById("session-rename-save").addEventListener("click", applySessionRename);
    document.getElementById("session-rename-input").addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        applySessionRename();
      }
    });
  }
  const groupDialog = document.getElementById("session-group-dialog");
  if (groupDialog) {
    document.getElementById("session-group-close").addEventListener("click", () => groupDialog.close());
    groupDialog.addEventListener("click", (event) => {
      if (event.target === event.currentTarget) groupDialog.close();
    });
    document.getElementById("session-group-apply").addEventListener("click", applySessionGroup);
    document.getElementById("session-group-new-create").addEventListener("click", createGroupAndAssign);
    document.getElementById("session-group-new-name").addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        createGroupAndAssign();
      }
    });
  }
  document.getElementById("session-dialog").addEventListener("click", (event) => {
    if (event.target === event.currentTarget) event.currentTarget.close();
  });
  document.getElementById("resume-button").addEventListener("click", async () => {
    const session = state.activeSession;
    if (!session) return;
    const button = document.getElementById("resume-button");
    button.disabled = true;
    try {
      const payload = await api("/api/resume", {
        method: "POST",
        body: JSON.stringify({ source: session.source, session_id: session.session_id }),
      });
      showToast(payload.message ? tb(payload.message) : t("toast.resume_sent"));
    } catch (error) {
      const raw = error.payload?.message;
      showToast(raw ? tb(raw) : t("toast.resume_failed"));
    } finally {
      button.disabled = session.resume_kind !== "cli" || session.source_missing || !session.workdir_exists || session.cli_available === false;
    }
  });
}

// ---- 设置页（阶段 2）：扫描间隔 + 索引维护 + 路径直达 ----

function fmtBytes(bytes) {
  if (!bytes || bytes <= 0) return "0 KB";
  if (bytes >= 1048576) return `${(bytes / 1048576).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

async function refreshMaintenance() {
  try {
    const result = await api("/api/maintenance");
    document.getElementById("maintenance-stats").textContent = t("settings.stats_line", {
      sessions: result.stats?.sessions ?? 0,
      threads: result.stats?.threads ?? 0,
      chat: result.stats?.chat_messages ?? 0,
      index: fmtBytes(result.index_bytes),
      uploads: fmtBytes(result.uploads_bytes),
    });
    document.getElementById("settings-datadir").textContent = result.data_dir || "";
  } catch (error) { /* 静默：统计失败不打断设置页 */ }
}

async function openSettings() {
  document.getElementById("settings-dialog").showModal();
  await refreshMaintenance();
  const settings = await api("/api/settings").catch(() => ({}));
  document.getElementById("settings-interval").value = settings.scan_interval_secs || 300;
}

async function openPath(target) {
  try {
    const result = await api("/api/open-path", {
      method: "POST",
      body: JSON.stringify({ target }),
    });
    showToast(result.path || t("settings.open_ok"));
  } catch (error) {
    showToast(error.payload?.message ? tb(error.payload.message) : t("open.failed"));
  }
}

// ---- 主题（auto/light/dark 三态；首帧前的解析在 index.html 内联脚本里，键与逻辑保持一致）----
const THEME_KEY = "session-trail.theme";

function resolveDark(pref) {
  return pref === "dark" ||
    (pref === "auto" && window.matchMedia("(prefers-color-scheme: dark)").matches);
}

function applyTheme() {
  const pref = localStorage.getItem(THEME_KEY) || "auto";
  document.documentElement.dataset.theme = resolveDark(pref) ? "dark" : "light";
  const button = document.getElementById("theme-toggle");
  if (button) {
    button.textContent = pref === "auto" ? "◐" : pref === "dark" ? "☾" : "☀";
    button.title = t("theme." + pref);
    button.setAttribute("aria-label", button.title);
  }
}

function cycleTheme() {
  const order = ["auto", "light", "dark"];
  const next = order[(order.indexOf(localStorage.getItem(THEME_KEY) || "auto") + 1) % order.length];
  try { localStorage.setItem(THEME_KEY, next); } catch (error) { /* 隐私模式 */ }
  applyTheme();
  showToast(t("theme." + next));
}

async function initialize() {
  const params = new URLSearchParams(window.location.search);
  const urlKey = params.get("key");
  if (urlKey) sessionStorage.setItem("session-trail-key", urlKey);
  apiKey = sessionStorage.getItem("session-trail-key") || "";
  if (!apiKey) {
    document.getElementById("loading").hidden = true;
    document.getElementById("refresh-button").disabled = true;
    showError(t("error.no_key"));
    return;
  }
  if (urlKey) history.replaceState({}, "", window.location.pathname);
  bindControls();
  // 设置页（阶段 2）
  document.getElementById("settings-button").addEventListener("click", openSettings);
  document.getElementById("settings-close").addEventListener("click", () => {
    document.getElementById("settings-dialog").close();
  });
  document.getElementById("settings-save").addEventListener("click", async () => {
    const seconds = Number(document.getElementById("settings-interval").value) || 300;
    try {
      await api("/api/settings", { method: "PUT", body: JSON.stringify({ scan_interval_secs: seconds }) });
      showToast(t("settings.saved"));
    } catch (error) {
      showToast(error.payload?.message ? tb(error.payload.message) : t("settings.save_failed"));
    }
  });
  document.getElementById("maintenance-backup").addEventListener("click", async (event) => {
    event.target.disabled = true;
    try {
      const result = await api("/api/maintenance/backup", { method: "POST" });
      showToast(t("settings.backed_up", { path: result.path || "" }));
      await refreshMaintenance();
    } catch (error) {
      showToast(t("open.failed"));
    }
    event.target.disabled = false;
  });
  document.getElementById("maintenance-vacuum").addEventListener("click", async (event) => {
    event.target.disabled = true;
    try {
      await api("/api/maintenance/vacuum", { method: "POST" });
      showToast(t("settings.vacuumed"));
      await refreshMaintenance();
    } catch (error) {
      showToast(t("open.failed"));
    }
    event.target.disabled = false;
  });
  for (const target of ["data", "uploads", "backups"]) {
    document.getElementById(`open-${target}`).addEventListener("click", () => openPath(target));
  }
  // 主题：三态循环 + 跟随系统变化
  document.getElementById("theme-toggle").addEventListener("click", cycleTheme);
  applyTheme();
  window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
    if ((localStorage.getItem(THEME_KEY) || "auto") === "auto") applyTheme();
  });
  await loadStatus();
  // 工作台能力开关：内容索引/聊天被禁用时收起对应入口。
  const chatTab = document.querySelector('.view-tab[data-view="chat"]');
  if (chatTab) chatTab.hidden = !state.workbench.chat_enabled;
  const searchInput = document.getElementById("global-search");
  if (!state.workbench.content_enabled) {
    searchInput.disabled = true;
    searchInput.placeholder = t("search.disabled_placeholder");
  }
  await Promise.all([loadFilterOptions(), loadTimeline()]);
  // 默认打开对话（AionUI 式工作台主视图）；记住用户上次的选择。
  let initialView = "chat";
  try { initialView = window.localStorage.getItem("session-trail.view") || "chat"; } catch (error) { /* 隐私模式 */ }
  if (initialView === "chat" && !state.workbench.chat_enabled) initialView = "timeline";
  switchView(initialView);
  window.setInterval(() => {
    if (!document.hidden) {
      Promise.all([loadStatus(), loadTimeline({ quiet: true })]).catch(() => {});
    }
  }, 30_000);
}

if (typeof document !== "undefined") {
  document.addEventListener("DOMContentLoaded", () => {
    initialize().catch(() => {
      document.getElementById("loading").hidden = true;
      showError(t("error.init_failed"));
    });
  });
}
