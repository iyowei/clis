/// 悬浮全屏十字准星辅助线插件 (`builtin.crosshair`, 默认关闭).
/// 仅当运行预设显式包含 `builtin.crosshair` 时由运行时实例化, 未激活时零开销且不渲染全屏十字准星.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrosshairPlugin;
