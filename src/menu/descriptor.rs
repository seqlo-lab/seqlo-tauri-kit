//! 菜单描述符：与 web `features/commands/descriptors.ts` 的 MenuNode 契约对齐。
//!
//! 这是「一份数据双端渲染」的 Rust 端：前端下发一份 JSON 描述符，本模块把它
//! 机械地映射成 Tauri 原生 Menu——不含任何业务条件判断（条件都在前端求值）。
//! 原生项 id 就是 web 的 commandId（带 context 时追加 `#n` 保证唯一），
//! 构建器同时返回 id → `{ commandId, context }` 映射；`on_menu_event` 查表后
//! 统一 emit 给前端执行，参数不再编进 id 字符串。
//!
//! `#[serde(tag = "kind")]` 与 TS 的 `kind` 判别字段对齐；未知字段忽略（serde 默认），
//! 让前端加元数据字段时无需同步改 Rust。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Runtime};

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind")]
pub enum MenuNode {
    #[serde(rename = "command")]
    Command {
        // TS 契约是 camelCase；Rust 内部用 snake_case。
        #[serde(rename = "commandId")]
        command_id: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        accel: Option<String>,
        #[serde(default)]
        disabled: bool,
        /// 原生项禁用不展示理由（MenuItem 只有 enabled 布尔），拼进 label 后缀。
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        checked: bool,
        /// 点击时随 menu-action 回传的附加参数（assetId / panelId 等）。
        #[serde(default)]
        context: Map<String, Value>,
    },
    #[serde(rename = "submenu")]
    Submenu {
        label: String,
        #[serde(default)]
        children: Vec<MenuNode>,
        #[serde(default)]
        disabled: bool,
    },
    #[serde(rename = "separator")]
    Separator,
    /// 系统原生语义项（关于/剪切/复制/粘贴/全选/关窗/最小化/缩放）。
    /// 由 Rust 映射到 PredefinedMenuItem，不自绘、不 emit 业务事件。
    /// `label` / `accel` / `commandId` 只供自绘端使用，原生端取 label 作为菜单文案。
    #[serde(rename = "predefined")]
    Predefined {
        predefined: PredefinedKind,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        accel: Option<String>,
        #[serde(default)]
        command_id: Option<String>,
        #[serde(default)]
        disabled: bool,
    },
    /// 仅自绘渲染的分节标题，原生忽略。
    #[serde(rename = "group-label")]
    GroupLabel {
        #[serde(default)]
        label: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PredefinedKind {
    About,
    Cut,
    Copy,
    Paste,
    SelectAll,
    CloseWindow,
    Minimize,
    Maximize,
    Separator,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MenuSurfaceDto {
    #[serde(default)]
    pub id: String,
    pub roots: Vec<MenuNode>,
}

/// 原生菜单项 → 前端命令。序列化形态与 TS `MenuActionPayload` 一致（camelCase）。
#[derive(Debug, Clone, Serialize)]
pub struct MenuActionPayload {
    #[serde(rename = "commandId")]
    pub command_id: String,
    pub context: Value,
}

/// 构建结果：菜单本体 + 原生 id → 命令/上下文映射。宿主把映射存进全局状态，
/// `on_menu_event` 用事件里的原生 id 查表后 emit `menu-action`。
pub struct BuiltMenu<R: Runtime> {
    pub menu: Menu<R>,
    pub actions: HashMap<String, MenuActionPayload>,
}

/// 把一个 MenuNode 映射成原生菜单项。返回 (可显示项, 勾选项) 两类借用句柄的拥有者。
/// 通过枚举拥有类型避免 `Vec<&dyn IsMenuItem>` 的生命周期问题。
enum BuiltItem<R: Runtime> {
    Command(MenuItem<R>),
    Check(CheckMenuItemHolder<R>),
    Submenu(Submenu<R>),
    Predefined(PredefinedMenuItem<R>),
}

/// CheckMenuItem 单独包一层，便于统一持有。
struct CheckMenuItemHolder<R: Runtime>(CheckMenuItem<R>);

impl<R: Runtime> BuiltItem<R> {
    fn as_dyn(&self) -> &dyn IsMenuItem<R> {
        match self {
            BuiltItem::Command(i) => i,
            BuiltItem::Check(i) => &i.0,
            BuiltItem::Submenu(i) => i,
            BuiltItem::Predefined(i) => i,
        }
    }
}

/// TS 用 `Mod+N` 表达跨平台修饰键，Tauri 侧对应 `CmdOrCtrl+N`。
/// 这里只做词法归一，不解释任何业务语义。
fn normalize_accel(accel: Option<&String>) -> Option<String> {
    accel.map(|s| {
        if s.starts_with("Mod+") {
            format!("CmdOrCtrl+{}", &s[4..])
        } else {
            s.clone()
        }
    })
}

/// 给同一 commandId 的多个原生项分配唯一 id；带 context 的项必须独立。
fn unique_native_id(actions: &HashMap<String, MenuActionPayload>, command_id: &str) -> String {
    if !actions.contains_key(command_id) {
        return command_id.to_string();
    }
    let mut n = 1;
    loop {
        let id = format!("{command_id}#{n}");
        if !actions.contains_key(&id) {
            return id;
        }
        n += 1;
    }
}

/// 按描述符构建整棵原生应用菜单。所有条件（label/accel/disabled/checked/子菜单结构）
/// 都来自前端描述符，本函数只做映射，不解释任何业务 id。
pub fn build_menu_from_descriptor<R: Runtime>(
    app: &AppHandle<R>,
    surface: &MenuSurfaceDto,
) -> tauri::Result<BuiltMenu<R>> {
    let mut built: Vec<BuiltItem<R>> = Vec::new();
    let mut actions: HashMap<String, MenuActionPayload> = HashMap::new();
    for node in &surface.roots {
        if let Some(item) = build_item(app, node, &mut actions)? {
            built.push(item);
        }
    }
    let refs: Vec<&dyn IsMenuItem<R>> = built.iter().map(|i| i.as_dyn()).collect();
    Ok(BuiltMenu {
        menu: Menu::with_items(app, &refs)?,
        actions,
    })
}

fn build_item<R: Runtime>(
    app: &AppHandle<R>,
    node: &MenuNode,
    actions: &mut HashMap<String, MenuActionPayload>,
) -> tauri::Result<Option<BuiltItem<R>>> {
    let item = match node {
        MenuNode::Separator => BuiltItem::Predefined(PredefinedMenuItem::separator(app)?),
        MenuNode::GroupLabel { .. } => return Ok(None), // 原生忽略分节标题
        MenuNode::Predefined { predefined, label, .. } => {
            BuiltItem::Predefined(build_predefined(app, predefined, label.as_deref())?)
        }
        MenuNode::Command {
            command_id,
            label,
            accel,
            disabled,
            reason,
            checked,
            context,
        } => {
            let mut text = label.clone().unwrap_or_else(|| command_id.clone());
            if *disabled {
                if let Some(r) = reason {
                    text.push_str(" · ");
                    text.push_str(r);
                }
            }
            let native_id = unique_native_id(actions, command_id);
            actions.insert(
                native_id.clone(),
                MenuActionPayload {
                    command_id: command_id.clone(),
                    context: Value::Object(context.clone()),
                },
            );
            let accel = normalize_accel(accel.as_ref());
            if *checked {
                BuiltItem::Check(CheckMenuItemHolder(CheckMenuItem::with_id(
                    app,
                    &native_id,
                    text,
                    !*disabled,
                    *checked,
                    accel.as_deref(),
                )?))
            } else {
                BuiltItem::Command(MenuItem::with_id(
                    app,
                    &native_id,
                    text,
                    !*disabled,
                    accel.as_deref(),
                )?)
            }
        }
        MenuNode::Submenu {
            label,
            children,
            disabled,
        } => {
            let mut child_built: Vec<BuiltItem<R>> = Vec::new();
            for child in children {
                if let Some(i) = build_item(app, child, actions)? {
                    child_built.push(i);
                }
            }
            let child_refs: Vec<&dyn IsMenuItem<R>> =
                child_built.iter().map(|i| i.as_dyn()).collect();
            BuiltItem::Submenu(Submenu::with_items(app, label, !*disabled, &child_refs)?)
        }
    };
    Ok(Some(item))
}

fn build_predefined<R: Runtime>(
    app: &AppHandle<R>,
    kind: &PredefinedKind,
    label: Option<&str>,
) -> tauri::Result<PredefinedMenuItem<R>> {
    match kind {
        PredefinedKind::About => PredefinedMenuItem::about(app, label, None),
        PredefinedKind::Cut => PredefinedMenuItem::cut(app, label),
        PredefinedKind::Copy => PredefinedMenuItem::copy(app, label),
        PredefinedKind::Paste => PredefinedMenuItem::paste(app, label),
        PredefinedKind::SelectAll => PredefinedMenuItem::select_all(app, label),
        PredefinedKind::CloseWindow => PredefinedMenuItem::close_window(app, label),
        PredefinedKind::Minimize => PredefinedMenuItem::minimize(app, label),
        PredefinedKind::Maximize => PredefinedMenuItem::maximize(app, label),
        PredefinedKind::Separator => PredefinedMenuItem::separator(app),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserialize_tagged_menu_nodes() {
        let json = r#"{
          "id": "app.menubar",
          "roots": [
            {"kind":"submenu","label":"文件","children":[
              {"kind":"command","commandId":"file.newProject","label":"新建工程","accel":"Mod+N"},
              {"kind":"predefined","predefined":"closeWindow","label":"关闭窗口"}
            ]},
            {"kind":"separator"}
          ]
        }"#;
        let dto: MenuSurfaceDto = serde_json::from_str(json).unwrap();
        assert_eq!(dto.id, "app.menubar");
        assert_eq!(dto.roots.len(), 2);
        match &dto.roots[0] {
            MenuNode::Submenu { label, children, .. } => {
                assert_eq!(label, "文件");
                assert_eq!(children.len(), 2);
                assert!(matches!(children[0], MenuNode::Command { .. }));
                assert!(matches!(children[1], MenuNode::Predefined { .. }));
            }
            _ => panic!("第一个节点应为 submenu"),
        }
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let json = r#"{"kind":"command","commandId":"x","context":{"a":1},"danger":true}"#;
        let node: MenuNode = serde_json::from_str(json).unwrap();
        match node {
            MenuNode::Command { command_id, context, .. } => {
                assert_eq!(command_id, "x");
                assert_eq!(context.get("a"), Some(&Value::from(1)));
            }
            _ => panic!("应为 command 节点"),
        }
    }

    #[test]
    fn action_payload_uses_camel_case() {
        let payload = MenuActionPayload {
            command_id: "view.panel.toggle".into(),
            context: serde_json::json!({ "panelId": "timeline" }),
        };
        let value = serde_json::to_value(&payload).unwrap();
        assert_eq!(value["commandId"], "view.panel.toggle");
        assert_eq!(value["context"]["panelId"], "timeline");
    }

    #[test]
    fn normalize_mod_accelerator() {
        assert_eq!(normalize_accel(Some(&"Mod+N".to_string())).as_deref(), Some("CmdOrCtrl+N"));
        assert_eq!(normalize_accel(Some(&"Shift+?".to_string())).as_deref(), Some("Shift+?"));
    }

    #[test]
    fn unique_id_falls_back_for_duplicate_command() {
        let mut actions = HashMap::new();
        actions.insert(
            "view.panel.toggle".to_string(),
            MenuActionPayload {
                command_id: "view.panel.toggle".into(),
                context: Value::Null,
            },
        );
        assert_eq!(unique_native_id(&actions, "view.panel.toggle"), "view.panel.toggle#1");
        assert_eq!(unique_native_id(&actions, "file.newProject"), "file.newProject");
    }
}
