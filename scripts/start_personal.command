#!/bin/zsh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Run directly alongside a local macOS build or from the repository.
set -eu
umask 077
cd "${0:A:h}"

target_root="${CARGO_TARGET_DIR:-${PWD:h}/target}"
binary=""
for candidate in \
  "$target_root/release/workdeck-server" \
  "$target_root/debug/workdeck-server" \
  "$PWD/workdeck-server"; do
  if [[ -x "$candidate" ]]; then
    binary="$candidate"
    break
  fi
done
if [[ -z "$binary" ]]; then
  print '请先在 Workdeck 根目录运行 cargo build --release -p workdeck-server 或 python3 scripts/cargo_sibling.py build --locked -p workdeck-server'
  exit 1
fi

export WORKDECK_PERSONAL_OFFLINE=1
unset WORKDECK_OMLX_MODEL WORKDECK_OMLX_API_KEY WORKDECK_OMLX_SETTINGS

data="$HOME/Library/Application Support/Workdeck/Personal-v31"
authority="$HOME/Library/Application Support/Workdeck/Authority-Anchor"
if [[ -L "$authority" ]]; then
  print "安全校验失败：$authority 不能是符号链接。" >&2
  exit 1
fi
mkdir -p "$data" "$authority"
chmod 700 "$authority"

settings="$HOME/.omlx/settings.json"
default_omlx_model="Qwen4-35B-A3B-oQ3e-mtp"
if [[ -r "$settings" ]]; then
  print '默认使用本地规则。启用 oMLX 后，仅在你点选本机建议时读取本机鉴权配置并发送这一条记录。'
  print '请确认 127.0.0.1:8000 正在运行你信任的 oMLX 实例。'

  typeset -a detected_models
  detected_models=()
  if command -v python3 >/dev/null 2>&1; then
    while IFS= read -r model_id; do
      [[ -n "$model_id" ]] && detected_models+=("$model_id")
    done < <(
      WORKDECK_PROBE_SETTINGS="$settings" python3 - <<'PY' 2>/dev/null || true
import json, os, pathlib, urllib.request

settings_path = pathlib.Path(os.environ.get("WORKDECK_PROBE_SETTINGS", ""))
api_key = ""
try:
    if settings_path.is_file() and settings_path.stat().st_size <= 1024 * 1024:
        parsed = json.loads(settings_path.read_text(encoding="utf-8"))
        raw_key = (parsed.get("auth") or {}).get("api_key") or ""
        if isinstance(raw_key, str) and raw_key.strip() and not any(ord(c) < 32 or ord(c) == 127 for c in raw_key):
            api_key = raw_key
except Exception:
    api_key = ""

headers = {"Accept": "application/json"}
if api_key:
    headers["Authorization"] = f"Bearer {api_key}"

opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
req = urllib.request.Request("http://127.0.0.1:8000/v1/models", headers=headers, method="GET")
try:
    with opener.open(req, timeout=2) as resp:
        if resp.status == 200:
            payload = json.loads(resp.read(256 * 1024).decode("utf-8", errors="replace"))
            seen = set()
            for item in payload.get("data") or []:
                mid = item.get("id") if isinstance(item, dict) else None
                if isinstance(mid, str) and mid.strip() and mid not in seen and not any(ord(c) < 32 or ord(c) == 127 for c in mid):
                    seen.add(mid)
                    print(mid)
except Exception:
    pass
PY
    )
  fi

  selected_model="$default_omlx_model"
  if (( ${#detected_models} == 1 )); then
    selected_model="${detected_models[1]}"
    print "已从 http://127.0.0.1:8000/v1/models 检测到本机模型：$selected_model"
    answer=""
    read -r "answer?启用本机 ${selected_model}？[y/N] " || answer=""
    if [[ "$answer" == [yY] ]]; then
      export WORKDECK_OMLX_SETTINGS="$settings"
      export WORKDECK_OMLX_MODEL="$selected_model"
    fi
  elif (( ${#detected_models} > 1 )); then
    selected_model="${detected_models[1]}"
    print '已从 http://127.0.0.1:8000/v1/models 检测到以下本机模型：'
    integer idx=1
    for m in "${detected_models[@]}"; do
      print "  [$idx] $m"
      idx+=1
    done
    answer=""
    read -r "answer?启用本机模型？输入 y（默认 ${selected_model}）、编号 1-${#detected_models}，或 N 跳过：[y/N] " || answer=""
    if [[ "$answer" == [yY] ]]; then
      export WORKDECK_OMLX_SETTINGS="$settings"
      export WORKDECK_OMLX_MODEL="$selected_model"
    elif [[ "$answer" == <-> ]] && (( answer >= 1 && answer <= ${#detected_models} )); then
      export WORKDECK_OMLX_SETTINGS="$settings"
      export WORKDECK_OMLX_MODEL="${detected_models[$answer]}"
    fi
  else
    print "未从 http://127.0.0.1:8000/v1/models 探测到在线模型，回退默认模型：$default_omlx_model"
    answer=""
    read -r "answer?启用本机 ${default_omlx_model}？[y/N] " || answer=""
    if [[ "$answer" == [yY] ]]; then
      export WORKDECK_OMLX_SETTINGS="$settings"
      export WORKDECK_OMLX_MODEL="$default_omlx_model"
    fi
  fi
fi

print "使用服务端二进制：$binary"
print "本地数据保存在 $data"
print "防回滚权威锚点保存在 $authority"
print '打开 http://127.0.0.1:8792/#today ，首次使用请创建本地个人空间。按 Ctrl+C 结束。'
exec "$binary" --web-dir "$PWD/.embedded" --bind 127.0.0.1:8792 --data-dir "$data" --authority-dir "$authority"
