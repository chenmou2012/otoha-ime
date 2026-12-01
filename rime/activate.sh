#!/usr/bin/env bash
# 显式由用户触发的桌面输入法激活与重启脚本；install.sh 不会自动调用。
set -euo pipefail
umask 077
base="$HOME/.local/share/otoha"
addon="$HOME/.local/share/fcitx5/addon/rime.conf"
[[ -f "$base/rime-addon.conf" && -x "$HOME/.local/libexec/otoha/otoha-runtime" ]]
[[ "$(pkg-config --modversion rime)" == 1.17.* ]]
[[ "$(pkg-config --modversion Fcitx5Core)" == 5.1.* ]]
[[ "$(pacman -Q fcitx5-rime | awk '{print $2}')" == 5.1.16-* ]]
command -v kwriteconfig6 >/dev/null
command -v jq >/dev/null
command -v gdbus >/dev/null
command -v qdbus6 >/dev/null
[[ "$XDG_SESSION_TYPE" == wayland ]]
[[ -f /usr/share/applications/fcitx5-wayland-launcher.desktop ]]
restart_fcitx() {
  kwriteconfig6 --file kwinrc --group Wayland --key InputMethod --notify ''
  sleep 1
  fcitx5-remote -e || true
  sleep 1
  kwriteconfig6 --file kwinrc --group Wayland --key InputMethod --notify /usr/share/applications/fcitx5-wayland-launcher.desktop
  for _ in $(seq 1 50); do
    if fcitx5-remote >/dev/null 2>&1; then return; fi
    sleep 0.2
  done
  return 1
}
if [[ ! -f "$base/rime-activation-state" ]]; then
  if [[ -e "$addon" ]]; then
    cp -p "$addon" "$base/rime-addon.previous"
    printf 'existing\n' > "$base/rime-activation-state"
  else printf 'absent\n' > "$base/rime-activation-state"; fi
fi
rollback() {
  trap - ERR
  bash "$HOME/.local/libexec/otoha/otoha-rime-deactivate" --restart || true
  printf '%s\n' '激活失败，已自动回滚至先前的 Rime 适配器。' >&2
}
trap rollback ERR
install -m 600 "$base/rime-addon.conf" "$addon.new"
mv -f "$addon.new" "$addon"
systemctl --user enable otoha-worker.service
systemctl --user restart otoha-worker.service
ready=false
for _ in $(seq 1 50); do
  if "$HOME/.local/libexec/otoha/otoha-runtime" status "$XDG_RUNTIME_DIR/otoha/worker.sock" 2>/dev/null | jq -e '.model_ready == true' >/dev/null; then ready=true; break; fi
  sleep 0.2
done
[[ "$ready" == true ]]
restart_fcitx
fcitx5-remote -s rime
fcitx5-remote -o
loaded=false
for _ in $(seq 1 25); do
  for task_pid in $(pgrep -u "$(id -u)" -x fcitx5); do
    if rg -q '/rime-otoha-adapter.so' "/proc/$task_pid/maps" && rg -q '/librime-otoha.so' "/proc/$task_pid/maps"; then loaded=true; break; fi
  done
  [[ "$loaded" == false ]] || break
  sleep 0.2
done
[[ "$loaded" == true ]]
gdbus call --session --dest org.fcitx.Fcitx5 --object-path /controller --method org.fcitx.Fcitx.Controller1.SetConfig fcitx://config/addon/rime/deploy "<''>" >/dev/null
deployed=false
for _ in $(seq 1 150); do
  if qdbus6 org.fcitx.Fcitx5 /rime org.fcitx.Fcitx.Rime1.ListAllSchemas 2>/dev/null | rg -q '^otoha$' &&
     rg -q 'schema: otoha$' "$HOME/.local/share/fcitx5/rime/build/default.yaml"; then deployed=true; break; fi
  sleep 0.2
done
[[ "$deployed" == true ]]
trap - ERR
printf '%s\n' '零雾凇 Otoha Rime 接入层已激活。请在 Rime 方案菜单（Ctrl+`）选择「Otoha 音羽」，并在 Otoha Studio 中随时切换全拼或双拼。' '回滚命令：~/.local/libexec/otoha/otoha-rime-deactivate --restart'
