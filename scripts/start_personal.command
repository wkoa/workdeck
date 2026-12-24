#!/bin/zsh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Run directly alongside a local macOS build or from the repository.
set -eu
umask 077
cd "${0:A:h}"
binary="$PWD/workdeck-server"
if [[ ! -x "$binary" ]]; then
  binary="${CARGO_TARGET_DIR:-${PWD:h}/target}/debug/workdeck-server"
fi
if [[ ! -x "$binary" ]]; then
  print '请先在 Workdeck 根目录运行 python3 scripts/cargo_sibling.py build --locked -p workdeck-server'
  exit 1
fi
export WORKDECK_PERSONAL_OFFLINE=1
unset WORKDECK_OMLX_MODEL WORKDECK_OMLX_API_KEY WORKDECK_OMLX_SETTINGS
data="$HOME/Library/Application Support/Workdeck/Personal-v31"
mkdir -p "$data"
settings="$HOME/.omlx/settings.json"
if [[ -r "$settings" ]]; then
  print '默认使用本地规则。启用 oMLX 后，仅在你点选本机建议时读取本机鉴权配置并发送这一条记录。'
  print '请确认 127.0.0.1:8000 正在运行你信任的 oMLX 实例。'
  read -r "answer?启用本机 Qwen4-35B-A3B-oQ3e-mtp？[y/N] "
  if [[ "$answer" == [yY] ]]; then
    export WORKDECK_OMLX_SETTINGS="$settings"
    export WORKDECK_OMLX_MODEL="Qwen4-35B-A3B-oQ3e-mtp"
  fi
fi
print "本地数据保存在 $data"
print '打开 http://127.0.0.1:8792/#today ，首次使用请创建本地个人空间。按 Ctrl+C 结束。'
exec "$binary" --web-dir "$PWD/.embedded" --bind 127.0.0.1:8792 --data-dir "$data"
