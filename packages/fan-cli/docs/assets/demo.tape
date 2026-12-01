# 在仓库根目录执行重录 (需要 vhs 与 bun):
#   vhs packages/fan-cli/docs/assets/demo.tape
Output "packages/fan-cli/docs/assets/demo.gif"

Set Shell "zsh"
Set FontFamily "Hack Nerd Font Mono"
Set FontSize 16
Set Width 880
Set Height 580
Set Padding 28
Set Margin 18
Set MarginFill "#0f111a"
Set BorderRadius 12
Set WindowBar Colorful
Set Theme "TokyoNight"
Set Framerate 24
Set TypingSpeed 50ms
Set CursorBlink false

Hide
Type 'export FAN_DEMO_STATE=$(mktemp -t fan-demo-state)'
Enter
Type 'fan() { bun packages/fan-cli/scripts/demo-shim.ts "$@"; }'
Enter
Type 'rm -f "$FAN_DEMO_STATE" && PROMPT="%F{cyan}❯%f " && clear'
Enter
Sleep 300ms
Show

Sleep 150ms
Type "fan max"
Enter
Sleep 2.2s

Type "fan auto"
Enter
Sleep 2.6s

Hide
Type 'rm -f "$FAN_DEMO_STATE"'
Enter
