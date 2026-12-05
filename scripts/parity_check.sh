#!/bin/sh
# Python 版与 Rust 桌面版的扫描结果对照（parity 校验）。
#
# 用法：scripts/parity_check.sh [rust-bin]
#   rust-bin 默认 desktop/src-tauri/target/debug/session-trail-desktop
#
# 同一合成 HOME fixture 上分别跑两版的扫描，比较会话核心字段
# （source/session_id/workdir/title/created_at/updated_at）。

set -e

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
RUST_BIN=${1:-"$REPO_ROOT/desktop/src-tauri/target/debug/session-trail-desktop"}
PY=${SESSION_TRAIL_PYTHON:-python3}

FIXTURE=$(mktemp -d /tmp/st-parity-home-XXXX)
PY_DATA=$(mktemp -d /tmp/st-parity-pydata-XXXX)
RS_DATA=$(mktemp -d /tmp/st-parity-rsdata-XXXX)
trap 'rm -rf "$FIXTURE" "$PY_DATA" "$RS_DATA"' EXIT

# ---- 合成 fixture：kimi-code（会话元数据 + 正文）与 claude-code ----
mkdir -p "$FIXTURE/.kimi-code/sessions/wm_1/agents/main"
mkdir -p "$FIXTURE/.claude/projects/-tmp-parity"

cat > "$FIXTURE/.kimi-code/session_index.jsonl" <<'EOF'
{"sessionId":"wm_1","sessionDir":"sessions/wm_1","workDir":"/home/u/parity"}
EOF
cat > "$FIXTURE/.kimi-code/sessions/wm_1/state.json" <<'EOF'
{"id":"wm_1","cwd":"/home/u/parity","title":"对聚会话","createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T01:00:00Z","archived":false}
EOF
cat > "$FIXTURE/.kimi-code/sessions/wm_1/agents/main/wire.jsonl" <<'EOF'
{"type":"context.append_message","time":1767225600,"message":{"role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":"对照第一问"}]}}
{"type":"context.append_message","time":1767225601,"message":{"role":"assistant","content":[{"type":"text","text":"对照第一答"}]}}
EOF

cat > "$FIXTURE/.claude/projects/-tmp-parity/abc.jsonl" <<'EOF'
{"type":"user","sessionId":"abc","cwd":"/home/u/parity","timestamp":"2026-01-02T00:00:00Z","message":{"content":"claude 对照问"}}
{"type":"assistant","sessionId":"abc","timestamp":"2026-01-02T00:05:00Z","message":{"content":[{"type":"text","text":"claude 对照答"}]}}
EOF

# ---- Python 版扫描 + 无头 serve 导出（API 与 Rust 同形，limit 一致）----
cd "$REPO_ROOT"
rm -f /tmp/st-parity-pyserve.log /tmp/st-parity-rs.log
PYTHONPATH=src "$PY" -m session_trail --home "$FIXTURE" --data-dir "$PY_DATA" scan >/dev/null
PYTHONPATH=src "$PY" -m session_trail --home "$FIXTURE" --data-dir "$PY_DATA" serve --no-browser --no-watch --port 17995 \
  > /tmp/st-parity-pyserve.log 2>&1 &
PY_SERVE=$!
i=0
while [ "$i" -lt 30 ]; do
  grep -q "key=" /tmp/st-parity-pyserve.log 2>/dev/null && break
  i=$((i + 1))
  sleep 1
done
PY_URL=$(grep -o "http://127.0.0.1:[0-9]*/?key=.*" /tmp/st-parity-pyserve.log | head -1)
PY_KEY=${PY_URL##*key=}
curl -sf -H "X-Session-Trail-Key: $PY_KEY" "http://127.0.0.1:17995/api/sessions?limit=1000" \
  | "$PY" -c '
import json, sys
data = json.load(sys.stdin)
rows = sorted(data["sessions"], key=lambda item: (item["source"], item["session_id"]))
for row in rows:
    keep = {key: row[key] for key in ("source", "session_id", "workdir", "title", "created_at", "updated_at")}
    print(json.dumps(keep, ensure_ascii=False, sort_keys=True))
' > /tmp/st-parity-py.txt
kill "$PY_SERVE" 2>/dev/null || true

# ---- Rust 版无头 serve + 导出 ----
"$RUST_BIN" serve --port 17999 --home "$FIXTURE" --data-dir "$RS_DATA" --no-watch --no-content-index \
  > /tmp/st-parity-rs.log 2>&1 &
RS_PID=$!
i=0
while [ "$i" -lt 30 ]; do
  grep -q "key=" /tmp/st-parity-rs.log 2>/dev/null && break
  i=$((i + 1))
  sleep 1
done
URL=$(grep -o "http://127.0.0.1:[0-9]*/?key=.*" /tmp/st-parity-rs.log | head -1)
KEY=${URL##*key=}
curl -sf -H "X-Session-Trail-Key: $KEY" "http://127.0.0.1:17999/api/sessions?limit=1000" \
  | "$PY" -c '
import json, sys
data = json.load(sys.stdin)
rows = sorted(data["sessions"], key=lambda item: (item["source"], item["session_id"]))
for row in rows:
    keep = {key: row[key] for key in ("source", "session_id", "workdir", "title", "created_at", "updated_at")}
    print(json.dumps(keep, ensure_ascii=False, sort_keys=True))
' > /tmp/st-parity-rs.txt
kill "$RS_PID" 2>/dev/null || true

# ---- 对照 ----
if diff -u /tmp/st-parity-py.txt /tmp/st-parity-rs.txt; then
  echo "PARITY OK: $(wc -l < /tmp/st-parity-py.txt) sessions identical"
else
  echo "PARITY MISMATCH" >&2
  exit 1
fi
