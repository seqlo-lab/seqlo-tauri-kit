//! 菜单描述符的双端渲染契约：前端下发 MenuSurface JSON，本模块机械映射成原生 Menu。
//! 详情见 [`descriptor`]。

pub mod descriptor;

pub use descriptor::{build_menu_from_descriptor, MenuActionPayload, MenuSurfaceDto};
