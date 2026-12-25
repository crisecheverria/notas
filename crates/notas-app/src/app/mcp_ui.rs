//! The MCP Server panel: everything needed to connect an agent to this vault.

use super::*;

const ABOUT: &str = "Notas ships an MCP server (notas-mcp) that lets agents such as Claude \
                     Code list, read, create, patch and search your notes. It runs over \
                     stdio: your MCP client starts it on demand, so there is no port or \
                     password to configure. Changes agents make appear here live.";
const MISSING: &str = "notas-mcp was not found next to this app. Build it with \
                       `cargo build -p notas-mcp` (or --release).";
const TOOLS: &str = "list-notebooks · create-notebook · rename-notebook · delete-notebook · \
                     list-notes · read-note · create-note · update-note · patch-note · \
                     append-to-note · delete-note · search-notes · list-tags · tag-note · \
                     read-backlinks";

/// What an MCP client needs to know to start the server.
struct Server {
    vault: String,
    bin: String,
    /// The binary is where it should be.
    found: bool,
}

impl Server {
    fn new(vault: &Vault) -> Self {
        let bin = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("notas-mcp")))
            .unwrap_or_else(|| "notas-mcp".into());
        Self {
            vault: vault.root().display().to_string(),
            found: bin.is_file(),
            bin: bin.display().to_string(),
        }
    }

    fn claude_command(&self) -> String {
        let Self { bin, vault, .. } = self;
        format!("claude mcp add notas -- \"{bin}\" --vault \"{vault}\"")
    }

    fn json_config(&self) -> String {
        serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": { "notas": { "command": self.bin, "args": ["--vault", self.vault] } }
        }))
        .unwrap_or_default()
    }
}

/// Labelled text with a button that copies it.
fn copy_block(id: &'static str, label: &'static str, text: String, cx: &Context<NotasApp>) -> Div {
    let theme = cx.theme();
    let copy = text.clone();
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .child(div().flex_1().text_sm().font_semibold().child(label))
                .child(
                    Button::new(id)
                        .ghost()
                        .xsmall()
                        .icon(IconName::Copy)
                        .label("Copy")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            this.status = "Copied to clipboard".into();
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .p_3()
                .rounded_lg()
                .bg(theme.muted.opacity(0.6))
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .child(text),
        )
}

impl NotasApp {
    pub(super) fn render_mcp_panel(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let shown = self.mcp.shown();
        modal::backdrop_motion(
            "mcp-motion",
            shown,
            modal::modal_backdrop("mcp-backdrop")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_presence(modal::mcp, false, None, cx);
                }))
                .child(modal::card_motion(
                    "mcp-card-motion",
                    shown,
                    self.render_mcp_card(cx),
                    16.,
                )),
        )
    }

    fn render_mcp_card(&self, cx: &Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let server = Server::new(&self.vault);
        let close = modal::close_button("mcp-close").on_click(cx.listener(|this, _, _, cx| {
            this.set_presence(modal::mcp, false, None, cx);
        }));
        self.modal_card("mcp-card", 680., cx)
            .max_h(px(640.))
            .overflow_y_scroll()
            .child(modal::modal_header(
                IconName::Plug,
                modal::TINT_ORANGE,
                "MCP Server",
                Some("Let agents such as Claude Code read and edit this vault.".into()),
                Some(close),
                theme,
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(ABOUT),
            )
            .child(copy_block("copy-vault", "Vault", server.vault.clone(), cx))
            .child(copy_block(
                "copy-bin",
                "Server binary",
                server.bin.clone(),
                cx,
            ))
            .when(!server.found, |d| {
                d.child(div().text_sm().text_color(theme.danger).child(MISSING))
            })
            .child(copy_block(
                "copy-claude",
                "Add to Claude Code",
                server.claude_command(),
                cx,
            ))
            .child(copy_block(
                "copy-json",
                "Generic MCP client config (JSON)",
                server.json_config(),
                cx,
            ))
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().font_semibold().child("Tools"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(TOOLS),
                    ),
            )
    }
}
