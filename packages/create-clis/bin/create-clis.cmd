@echo off
rem create-clis 启动器 (Windows): 挑选运行时 (Bun 优先, 其次 Node) 后启动真实入口。
rem 全程只用单行 if 判定 (不用标签与括号块), 防回退 Node 时误传 Bun 参数。
rem 使用 for 的 PATH 展开修饰符 (仅在 PATH 条目内查找, 避免 cmd 默认优先搜索当前工作目录)。
setlocal
set "ROOT=%~dp0.."
set "ENTRY=%ROOT%\bin\create-clis.mjs"
set "BUNFIG=%ROOT%\bin\bunfig.toml"
set "RUNNER="
set "IS_BUN="

for %%I in (bun.com bun.exe) do if not defined RUNNER set "RUNNER=%%~$PATH:I"
if defined RUNNER set "IS_BUN=1"
if defined IS_BUN set "CLIS_BUN_ISOLATED=1"
if not defined RUNNER for %%I in (node.com node.exe) do if not defined RUNNER set "RUNNER=%%~$PATH:I"

if not defined RUNNER echo create-clis: bun or node not found in PATH 1>&2
if not defined RUNNER exit /b 1

if defined IS_BUN if not exist "%BUNFIG%" echo create-clis: missing bin/bunfig.toml 1>&2
if defined IS_BUN if not exist "%BUNFIG%" exit /b 1

rem Bun 恒定剥离脚本名后的首个 --, 无条件补垫一个 -- 可免检 %~1 (杜绝含内部双引号首参数触发 cmd.exe 引号奇偶反转注入)。
set "CLIS_ENTRY_ARGV1=%~f0"
if defined IS_BUN set "BUN_OPTIONS="
if defined IS_BUN set "BUN_INSPECT_PRELOAD="
if defined IS_BUN "%RUNNER%" "--config=%BUNFIG%" --no-env-file "%ENTRY%" -- %*
if not defined IS_BUN "%RUNNER%" "%ENTRY%" %*
exit /b %errorlevel%
