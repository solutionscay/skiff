//! Icons as GPUI SVG assets. GPUI draws an SVG as a mask in the element's
//! text color, so each glyph keeps its shape and takes its color at the call.
//! The agent glyphs and state marks are those of `appearance/agentIcon.ts`
//! and `appearance/stateIcon.ts`; the rest are the Lucide outlines the
//! desktop app uses.
use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
use skiff_core::session::{Role, SessionInfo};

const LUCIDE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"##;
const MARK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round">"##;
const GLYPH: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">"##;

const GEAR: &str = r##"<path d="M10.325 4.317c.426-1.756 2.924-1.756 3.35 0a1.724 1.724 0 002.573 1.066c1.543-.94 3.31.826 2.37 2.37a1.724 1.724 0 001.065 2.572c1.756.426 1.756 2.924 0 3.35a1.724 1.724 0 00-1.066 2.573c.94 1.543-.826 3.31-2.37 2.37a1.724 1.724 0 00-2.572 1.065c-.426 1.756-2.924 1.756-3.35 0a1.724 1.724 0 00-2.573-1.066c-1.543.94-3.31-.826-2.37-2.37a1.724 1.724 0 00-1.065-2.572c-1.756-.426-1.756-2.924 0-3.35a1.724 1.724 0 001.066-2.573c-.94-1.543.826-3.31 2.37-2.37.996.608 2.296.07 2.572-1.065z"></path><circle cx="12" cy="12" r="3"></circle>"##;

const ICONS: &[(&str, &str, &str)] = &[
    // Agents: a plain shape per agent, not a vendor logo.
    (
        "claude",
        GLYPH,
        r##"<g stroke="#000" stroke-width="2" stroke-linecap="round"><path d="M8 1.5v13M1.5 8h13M3.4 3.4l9.2 9.2M12.6 3.4l-9.2 9.2"/></g>"##,
    ),
    (
        "codex",
        GLYPH,
        r##"<path d="M8 1.5l5.6 3.25v6.5L8 14.5l-5.6-3.25v-6.5z" fill="none" stroke="#000" stroke-width="1.8" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.8" fill="#000"/>"##,
    ),
    (
        "gemini",
        GLYPH,
        r##"<path d="M8 1c.6 4.4 2.6 6.4 7 7-4.4.6-6.4 2.6-7 7-.6-4.4-2.6-6.4-7-7 4.4-.6 6.4-2.6 7-7z" fill="#000"/>"##,
    ),
    (
        "grok",
        GLYPH,
        r##"<circle cx="8" cy="8" r="5.8" fill="none" stroke="#000" stroke-width="1.8"/><path d="M3.2 12.8L12.8 3.2" stroke="#000" stroke-width="1.8" stroke-linecap="round"/>"##,
    ),
    (
        "opencode",
        GLYPH,
        r##"<path d="M5.5 2.5H2.5v11h3M10.5 2.5h3v11h-3" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="square"/>"##,
    ),
    (
        "hermes",
        GLYPH,
        r##"<path d="M8 1.5v13M3 3.5c1.5 1.5 3.5 1.5 5 0 1.5 1.5 3.5 1.5 5 0" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "pi",
        GLYPH,
        r##"<path d="M2 4h12M5.5 4v9.5M10.5 4v7.5c0 1.2.6 2 2 2" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "shell",
        GLYPH,
        r##"<path d="M2.5 4l4 4-4 4M8 12.5h5.5" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "other",
        GLYPH,
        r##"<rect x="2" y="3" width="12" height="10" fill="none" stroke="#000" stroke-width="1.6"/><path d="M4.5 6.5l2 1.5-2 1.5" fill="none" stroke="#000" stroke-width="1.4"/>"##,
    ),
    ("view-pin", LUCIDE, r#"<path d="M8 3H16M9 3V10L6 15H18L15 10V3M12 15V21"/>"#),
    // State marks.
    (
        "waiting-on",
        LUCIDE,
        r##"<circle cx="12" cy="12" r="10"/><path d="M12 7v5l3 2"/>"##,
    ),
    (
        "working",
        MARK,
        r##"<path d="M2 15h20l-4 5H6z"/><path d="M12 15V3l7 10h-7"/>"##,
    ),
    (
        "bell",
        MARK,
        r##"<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>"##,
    ),
    (
        "flag",
        MARK,
        r##"<path d="M5 21V4"/><path d="M5 4h13l-3 4.5 3 4.5H5"/>"##,
    ),
    (
        "ok",
        MARK,
        r##"<circle cx="12" cy="12" r="10"/><path d="M8 12l3 3 5-6"/>"##,
    ),
    (
        "failed",
        MARK,
        r##"<circle cx="12" cy="12" r="10"/><path d="M9 9l6 6M15 9l-6 6"/>"##,
    ),
    // Lucide outlines.
    ("chevron", LUCIDE, r##"<path d="m6 9 6 6 6-6"/>"##),
    ("chevron-right", LUCIDE, r##"<path d="m9 18 6-6-6-6"/>"##),
    (
        "plus",
        LUCIDE,
        r##"<path d="M5 12h14"/><path d="M12 5v14"/>"##,
    ),
    (
        "branch",
        LUCIDE,
        r##"<line x1="6" x2="6" y1="3" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"##,
    ),
    (
        "group",
        LUCIDE,
        r##"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/>"##,
    ),
    (
        "tree",
        LUCIDE,
        r##"<path d="M21 12h-8"/><path d="M21 6H8"/><path d="M21 18h-8"/><path d="M3 6v4c0 1.1.9 2 2 2h3"/><path d="M3 10v6c0 1.1.9 2 2 2h3"/>"##,
    ),
    (
        "monitor",
        LUCIDE,
        r##"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"##,
    ),
    (
        "folder",
        LUCIDE,
        r##"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"##,
    ),
    // The pane head's view controls and the status bar's memory mark, as `ui/runes.ts` draws them.
    (
        "view-maximize",
        LUCIDE,
        r##"<path d="M8 3H5C3.9 3 3 3.9 3 5V8M16 3H19C20.1 3 21 3.9 21 5V8M21 16V19C21 20.1 20.1 21 19 21H16M8 21H5C3.9 21 3 20.1 3 19V16"/>"##,
    ),
    (
        "view-restore",
        LUCIDE,
        r##"<path d="M3 8H6C7.1 8 8 7.1 8 6V3M16 3V6C16 7.1 16.9 8 18 8H21M21 16H18C16.9 16 16 16.9 16 18V21M8 21V18C8 16.9 7.1 16 6 16H3"/>"##,
    ),
    (
        "view-focus",
        LUCIDE,
        r##"<path d="M8 3H5C3.9 3 3 3.9 3 5V8M16 3H19C20.1 3 21 3.9 21 5V8M21 16V19C21 20.1 20.1 21 19 21H16M8 21H5C3.9 21 3 20.1 3 19V16M12 15C13.6569 15 15 13.6569 15 12C15 10.3431 13.6569 9 12 9C10.3431 9 9 10.3431 9 12C9 13.6569 10.3431 15 12 15Z"/>"##,
    ),
    // `hostIcon` of hostsPanel.ts: this computer.
    (
        "host",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.6">"##,
        r##"<rect x="3" y="4" width="18" height="12"/><path d="M8 20h8M12 16v4"/>"##,
    ),
    // `hostIcon` of hostsPanel.ts: a remote Host.
    (
        "host-remote",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.6">"##,
        r##"<rect x="3" y="4" width="18" height="7"/><rect x="3" y="13" width="18" height="7"/><path d="M7 7.5h1M7 16.5h1"/>"##,
    ),
    // The view tabs of `ui/tabIcons.ts`.
    (
        "tab-tree",
        LUCIDE,
        r##"<path d="M21 12h-8M21 6H8M21 18h-8M3 6v4c0 1.1.9 2 2 2h3M3 10v6c0 1.1.9 2 2 2h3"/>"##,
    ),
    (
        "tab-skippers",
        LUCIDE,
        r##"<path d="M5 10v5a5 5 0 0 0 5 5h4a5 5 0 0 0 5-5v-5M3 10h18M6 10a6 6 0 0 1 12 0M9.5 14v1.5M14.5 14v1.5"/>"##,
    ),
    (
        "tab-tasks",
        LUCIDE,
        r##"<path d="m3 17 2 2 4-4M3 7l2 2 4-4M13 6h8M13 12h8M13 18h8"/>"##,
    ),
    (
        "tab-schedules",
        LUCIDE,
        r##"<path d="M21 7.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h3.5M16 2v4M8 2v4M3 10h5M17.5 17.5 16 16.3V14"/><circle cx="16" cy="16" r="6"/>"##,
    ),
    // Task actions from workspace/ledger.ts.
    (
        "ledger-pane",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000" stroke-width="1.3">"##,
        r##"<rect x=".65" y="1.15" width="8.7" height="7.7"/><path d="M2.6 3.8 4.2 5 2.6 6.2M5.2 6.4h2"/>"##,
    ),
    (
        "ledger-result",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000" stroke-width="1.3">"##,
        r##"<path d="M2 .65h4L8.35 3v6.35H2z"/><path d="M5.8.65V3.2h2.55"/>"##,
    ),
    // Menu icons of `ui/runes.ts` (Rune Icons, Apache License 2.0).
    (
        "tools-pencil",
        LUCIDE,
        r##"<path d="M15 5L19 9M21.1739 6.81189C21.7026 6.28332 21.9997 5.56636 21.9998 4.81875C21.9999 4.07113 21.703 3.3541 21.1744 2.82539C20.6459 2.29668 19.9289 1.99961 19.1813 1.99951C18.4337 1.99942 17.7166 2.29632 17.1879 2.82489L3.84193 16.1739C3.60975 16.4054 3.43805 16.6904 3.34193 17.0039L2.02093 21.3559C1.99509 21.4424 1.99314 21.5342 2.01529 21.6217C2.03743 21.7092 2.08285 21.7891 2.14673 21.8529C2.21061 21.9167 2.29055 21.962 2.37809 21.984C2.46563 22.006 2.55749 22.0039 2.64393 21.9779L6.99693 20.6579C7.3101 20.5626 7.59511 20.392 7.82693 20.1609L21.1739 6.81189Z"/>"##,
    ),
    (
        "changes",
        LUCIDE,
        r##"<path d="M12 3v12"/><path d="M6 9h12"/><path d="M6 21h12"/>"##,
    ),
    (
        "files",
        LUCIDE,
        r##"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>"##,
    ),
    (
        "enter",
        LUCIDE,
        r##"<path d="M19 5v8H6m0 0 4-4m-4 4 4 4"/>"##,
    ),
    (
        "more",
        LUCIDE,
        r##"<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>"##,
    ),
    (
        "eye",
        LUCIDE,
        r##"<path d="M2.06202 12.3481C1.97868 12.1236 1.97868 11.8766 2.06202 11.6521C2.87372 9.68397 4.25153 8.00116 6.02079 6.81701C7.79004 5.63287 9.87106 5.00073 12 5.00073C14.129 5.00073 16.21 5.63287 17.9792 6.81701C19.7485 8.00116 21.1263 9.68397 21.938 11.6521C22.0214 11.8766 22.0214 12.1236 21.938 12.3481C21.1263 14.3163 19.7485 15.9991 17.9792 17.1832C16.21 18.3674 14.129 18.9995 12 18.9995C9.87106 18.9995 7.79004 18.3674 6.02079 17.1832C4.25153 15.9991 2.87372 14.3163 2.06202 12.3481Z"/><path d="M12 15C13.6569 15 15 13.6569 15 12C15 10.3431 13.6569 9 12 9C10.3431 9 9 10.3431 9 12C9 13.6569 10.3431 15 12 15Z"/>"##,
    ),
    (
        "eye-off",
        LUCIDE,
        r##"<path d="M10.733 5.07599C13.0624 4.7984 15.4186 5.29081 17.4419 6.47804C19.4652 7.66527 21.0442 9.48207 21.938 11.651C22.0214 11.8755 22.0214 12.1225 21.938 12.347C21.5705 13.238 21.0848 14.0755 20.494 14.837M14.084 14.158C13.5182 14.7045 12.7604 15.0069 11.9738 15C11.1872 14.9932 10.4348 14.6777 9.87856 14.1215C9.32233 13.5652 9.00683 12.8128 8.99999 12.0262C8.99316 11.2396 9.29554 10.4818 9.84201 9.91602M17.479 17.499C16.1525 18.2848 14.6725 18.776 13.1394 18.9394C11.6063 19.1028 10.056 18.9345 8.59365 18.4459C7.13133 17.9573 5.79121 17.1599 4.66423 16.1078C3.53725 15.0556 2.64977 13.7734 2.06202 12.348C1.97868 12.1235 1.97868 11.8765 2.06202 11.652C2.94865 9.50189 4.50869 7.69728 6.50802 6.50903M2 2L22 22"/>"##,
    ),
    (
        "code-copy",
        LUCIDE,
        r##"<path d="M4 16C2.9 16 2 15.1 2 14V4C2 2.9 2.9 2 4 2H14C15.1 2 16 2.9 16 4M10 8H20C21.1046 8 22 8.89543 22 10V20C22 21.1046 21.1046 22 20 22H10C8.89543 22 8 21.1046 8 20V10C8 8.89543 8.89543 8 10 8Z"/>"##,
    ),
    (
        "indicators-plus",
        LUCIDE,
        r##"<path d="M5 12H19M12 5V19"/>"##,
    ),
    ("indicators-minus", LUCIDE, r##"<path d="M5 12H19"/>"##),
    (
        "code-group",
        LUCIDE,
        r##"<path d="M3 7V5C3 3.9 3.9 3 5 3H7M17 3H19C20.1 3 21 3.9 21 5V7M21 17V19C21 20.1 20.1 21 19 21H17M7 21H5C3.9 21 3 20.1 3 19V17M8 7H13C13.5523 7 14 7.44772 14 8V11C14 11.5523 13.5523 12 13 12H8C7.44772 12 7 11.5523 7 11V8C7 7.44772 7.44772 7 8 7ZM11 12H16C16.5523 12 17 12.4477 17 13V16C17 16.5523 16.5523 17 16 17H11C10.4477 17 10 16.5523 10 16V13C10 12.4477 10.4477 12 11 12Z"/>"##,
    ),
    (
        "code-ungroup",
        LUCIDE,
        r##"<path d="M12 4H6C5.44772 4 5 4.44772 5 5V9C5 9.55228 5.44772 10 6 10H12C12.5523 10 13 9.55228 13 9V5C13 4.44772 12.5523 4 12 4Z"/><path d="M18 14H12C11.4477 14 11 14.4477 11 15V19C11 19.5523 11.4477 20 12 20H18C18.5523 20 19 19.5523 19 19V15C19 14.4477 18.5523 14 18 14Z"/>"##,
    ),
    (
        "indicators-square-stop",
        LUCIDE,
        r##"<path d="M19 3H5C3.89543 3 3 3.89543 3 5V19C3 20.1046 3.89543 21 5 21H19C20.1046 21 21 20.1046 21 19V5C21 3.89543 20.1046 3 19 3Z"/><path d="M14 9H10C9.44772 9 9 9.44772 9 10V14C9 14.5523 9.44772 15 10 15H14C14.5523 15 15 14.5523 15 14V10C15 9.44772 14.5523 9 14 9Z"/>"##,
    ),
    (
        "tools-trash-2",
        LUCIDE,
        r##"<path d="M10 11V17M14 11V17M19 6V20C19 20.5304 18.7893 21.0391 18.4142 21.4142C18.0391 21.7893 17.5304 22 17 22H7C6.46957 22 5.96086 21.7893 5.58579 21.4142C5.21071 21.0391 5 20.5304 5 20V6M3 6H21M8 6V4C8 3.46957 8.21071 2.96086 8.58579 2.58579C8.96086 2.21071 9.46957 2 10 2H14C14.5304 2 15.0391 2.21071 15.4142 2.58579C15.7893 2.96086 16 3.46957 16 4V6"/>"##,
    ),
    (
        "layouts-columns",
        LUCIDE,
        r##"<path d="M12 3V21M5 3H19C20.1046 3 21 3.89543 21 5V19C21 20.1046 20.1046 21 19 21H5C3.89543 21 3 20.1046 3 19V5C3 3.89543 3.89543 3 5 3Z"/>"##,
    ),
    (
        "layouts-panel-left",
        LUCIDE,
        r##"<path d="M9 3V21M5 3H19C20.1046 3 21 3.89543 21 5V19C21 20.1046 20.1046 21 19 21H5C3.89543 21 3 20.1046 3 19V5C3 3.89543 3.89543 3 5 3Z"/>"##,
    ),
    (
        "layouts-panel-bottom",
        LUCIDE,
        r##"<path d="M3 15H21M5 3H19C20.1046 3 21 3.89543 21 5V19C21 20.1046 20.1046 21 19 21H5C3.89543 21 3 20.1046 3 19V5C3 3.89543 3.89543 3 5 3Z"/>"##,
    ),
    (
        "playback-image",
        LUCIDE,
        r##"<path d="M21 14.9999L17.914 11.9139C17.5389 11.539 17.0303 11.3284 16.5 11.3284C15.9697 11.3284 15.4611 11.539 15.086 11.9139L6 20.9999M5 3H19C20.1046 3 21 3.89543 21 5V19C21 20.1046 20.1046 21 19 21H5C3.89543 21 3 20.1046 3 19V5C3 3.89543 3.89543 3 5 3ZM11 9C11 10.1046 10.1046 11 9 11C7.89543 11 7 10.1046 7 9C7 7.89543 7.89543 7 9 7C10.1046 7 11 7.89543 11 9Z"/>"##,
    ),
    (
        "tools-sparkles",
        LUCIDE,
        r##"<path d="M20 2V6M22 4H18M11.017 2.81395C11.0598 2.58456 11.1815 2.37737 11.3611 2.22827C11.5406 2.07917 11.7666 1.99756 12 1.99756C12.2333 1.99756 12.4593 2.07917 12.6389 2.22827C12.8184 2.37737 12.9401 2.58456 12.983 2.81395L14.034 8.37195C14.1086 8.7671 14.3006 9.13057 14.585 9.41492C14.8693 9.69928 15.2328 9.89131 15.628 9.96595L21.186 11.017C21.4153 11.0598 21.6225 11.1815 21.7716 11.3611C21.9207 11.5406 22.0023 11.7666 22.0023 12C22.0023 12.2333 21.9207 12.4593 21.7716 12.6389C21.6225 12.8184 21.4153 12.9401 21.186 12.983L15.628 14.034C15.2328 14.1086 14.8693 14.3006 14.585 14.585C14.3006 14.8693 14.1086 15.2328 14.034 15.628L12.983 21.186C12.9401 21.4153 12.8184 21.6225 12.6389 21.7716C12.4593 21.9207 12.2333 22.0023 12 22.0023C11.7666 22.0023 11.5406 21.9207 11.3611 21.7716C11.1815 21.6225 11.0598 21.4153 11.017 21.186L9.96595 15.628C9.89131 15.2328 9.69928 14.8693 9.41492 14.585C9.13057 14.3006 8.7671 14.1086 8.37195 14.034L2.81395 12.983C2.58456 12.9401 2.37737 12.8184 2.22827 12.6389C2.07917 12.4593 1.99756 12.2333 1.99756 12C1.99756 11.7666 2.07917 11.5406 2.22827 11.3611C2.37737 11.1815 2.58456 11.0598 2.81395 11.017L8.37195 9.96595C8.7671 9.89131 9.13057 9.69928 9.41492 9.41492C9.69928 9.13057 9.89131 8.7671 9.96595 8.37195L11.017 2.81395ZM6 20C6 21.1046 5.10457 22 4 22C2.89543 22 2 21.1046 2 20C2 18.8954 2.89543 18 4 18C5.10457 18 6 18.8954 6 20Z"/>"##,
    ),
    (
        "documents-file",
        LUCIDE,
        r##"<path d="M14 2H6C5.46957 2 4.96086 2.21072 4.58579 2.58579C4.21071 2.96086 4 3.46957 4 4V20C4 20.5304 4.21071 21.0391 4.58579 21.4142C4.96086 21.7893 5.46957 22 6 22H18C18.5304 22 19.0391 21.7893 19.4142 21.4142C19.7893 21.0391 20 20.5304 20 20V8M14 2C14.3166 1.99949 14.6301 2.06161 14.9225 2.18277C15.215 2.30394 15.4806 2.48176 15.704 2.706L19.292 6.294C19.5168 6.51751 19.6952 6.78335 19.8167 7.07616C19.9382 7.36898 20.0005 7.68297 20 8M14 2V7C14 7.26522 14.1054 7.51957 14.2929 7.70711C14.4804 7.89464 14.7348 8 15 8L20 8"/>"##,
    ),
    (
        "documents-folder-open",
        LUCIDE,
        r##"<path d="M6 14L7.5 11.1C7.66307 10.7761 7.91112 10.5027 8.21761 10.3089C8.5241 10.1152 8.8775 10.0084 9.24 9.99997H20M20 9.99997C20.3055 9.99944 20.6071 10.0689 20.8816 10.2031C21.1561 10.3372 21.3963 10.5325 21.5836 10.7738C21.7709 11.0152 21.9004 11.2963 21.9622 11.5955C22.024 11.8947 22.0164 12.2041 21.94 12.5L20.4 18.5C20.2886 18.9315 20.0362 19.3135 19.6829 19.5853C19.3296 19.857 18.8957 20.003 18.45 20H4C3.46957 20 2.96086 19.7893 2.58579 19.4142C2.21071 19.0391 2 18.5304 2 18V4.99997C2 4.46954 2.21071 3.96083 2.58579 3.58576C2.96086 3.21069 3.46957 2.99997 4 2.99997H7.9C8.23449 2.99669 8.56445 3.07736 8.8597 3.23459C9.15495 3.39183 9.40604 3.6206 9.59 3.89997L10.4 5.09997C10.5821 5.3765 10.83 5.60349 11.1215 5.76058C11.413 5.91766 11.7389 5.99992 12.07 5.99997H18C18.5304 5.99997 19.0391 6.21069 19.4142 6.58576C19.7893 6.96083 20 7.46954 20 7.99997V9.99997Z"/>"##,
    ),
    (
        "indicators-check",
        LUCIDE,
        r##"<path d="M20 6L9 17L4 12"/>"##,
    ),
    (
        "code-git-branch",
        LUCIDE,
        r##"<path d="M15 6C12.6131 6 10.3239 6.94821 8.63604 8.63604C6.94821 10.3239 6 12.6131 6 15M15 6C15 7.65685 16.3431 9 18 9C19.6569 9 21 7.65685 21 6C21 4.34315 19.6569 3 18 3C16.3431 3 15 4.34315 15 6ZM6 15V3M6 15C4.34315 15 3 16.3431 3 18C3 19.6569 4.34315 21 6 21C7.65685 21 9 19.6569 9 18C9 16.3431 7.65685 15 6 15Z"/>"##,
    ),
    (
        "indicators-square-arrow-out-up-right",
        LUCIDE,
        r##"<path d="M21 13V19C21 19.5304 20.7893 20.0391 20.4142 20.4142C20.0391 20.7893 19.5304 21 19 21H5C4.46957 21 3.96086 20.7893 3.58579 20.4142C3.21071 20.0391 3 19.5304 3 19V5C3 4.46957 3.21071 3.96086 3.58579 3.58579C3.96086 3.21071 4.46957 3 5 3H11M21 3L12 12M21 9V3H15"/>"##,
    ),
    (
        "schedule-refresh-cw",
        LUCIDE,
        r##"<path d="M3 12C3 9.61305 3.94821 7.32387 5.63604 5.63604C7.32387 3.94821 9.61305 3 12 3C14.516 3.00947 16.931 3.99122 18.74 5.74L21 8M16 8H21V3M21 12C21 14.3869 20.0518 16.6761 18.364 18.364C16.6761 20.0518 14.3869 21 12 21C9.48395 20.9905 7.06897 20.0088 5.26 18.26L3 16M3 21V16H8"/>"##,
    ),
    (
        "search",
        LUCIDE,
        r##"<circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/>"##,
    ),
    (
        "gear",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"##,
        GEAR,
    ),
    // The arrow of a picker.
    (
        "pick",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 5">"##,
        r##"<path d="M0 0h10L5 5z" fill="#000"/>"##,
    ),
    ("menu", LUCIDE, r##"<path d="M4 6h16M4 12h16M4 18h16"/>"##),
    ("x", LUCIDE, r##"<path d="M6 6l12 12M18 6L6 18"/>"##),
    (
        "memory",
        LUCIDE,
        r##"<path d="M4 6H20C21.1 6 22 6.9 22 8V16H2V8C2 6.9 2.9 6 4 6ZM6 16V19M10 16V19M14 16V19M18 16V19M6 10V12M10 10V12M14 10V12M18 10V12"/>"##,
    ),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"));
        Ok(ICONS
            .iter()
            .find(|(n, ..)| Some(*n) == name)
            .map(|(_, head, body)| Cow::Owned(format!("{head}{body}</svg>").into_bytes())))
    }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .map(|(n, ..)| format!("icons/{n}.svg").into())
            .collect())
    }
}

pub fn path(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}

/// The agent kind of a program name, as `agentKind` reads it.
fn by_program(word: &str) -> Option<&'static str> {
    Some(match word {
        "claude" => "claude",
        "codex" => "codex",
        "gemini" | "agy" => "gemini",
        "grok" => "grok",
        "opencode" => "opencode",
        "hermes" => "hermes",
        "pi" => "pi",
        _ => return None,
    })
}

const SHELLS: &[&str] = &[
    "bash", "zsh", "fish", "sh", "dash", "nu", "elvish", "xonsh", "ksh", "tcsh",
];

fn base(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_lowercase()
}

/// The foreground program when the daemon reads it; else the title, label and command.
pub fn agent_kind(s: &SessionInfo) -> &'static str {
    if let Some(prog) = &s.foreground_program {
        let prog = base(prog);
        return by_program(&prog).unwrap_or(if SHELLS.contains(&prog.as_str()) {
            "shell"
        } else {
            "other"
        });
    }
    let known = |v: &str| {
        v.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .find_map(by_program)
    };
    if let Some(k) = s
        .title
        .as_deref()
        .and_then(known)
        .or_else(|| known(&s.label))
    {
        return k;
    }
    let prog = base(&s.command);
    by_program(&prog).unwrap_or(
        if s.role == Role::Shell || SHELLS.contains(&prog.as_str()) {
            "shell"
        } else {
            "other"
        },
    )
}

/// The agent kind of a launch menu entry, from its id and command line.
pub fn agent_id_kind(id: &str, command: &str) -> &'static str {
    by_program(id)
        .or_else(|| {
            command
                .split_whitespace()
                .next()
                .map(base)
                .as_deref()
                .and_then(by_program)
        })
        .unwrap_or("other")
}

/// The glyph of agent `id` in `agents`, (id, command) pairs. An agent that
/// is not in the list goes by its id alone. An unknown program gets "other".
pub fn agent_in<'a>(agents: impl IntoIterator<Item = (&'a str, &'a str)>, id: &str) -> &'static str {
    let command = agents.into_iter().find(|a| a.0 == id).map_or("", |a| a.1);
    agent_id_kind(id, command)
}

/// Each glyph's own color, as in agentIcon.ts.
pub fn agent_color(kind: &str) -> u32 {
    match kind {
        "claude" => 0xd97757,
        "codex" => 0x10a37f,
        "gemini" => 0x8ab4f8,
        "grok" => 0xe6e8eb,
        "opencode" => 0xe0c07e,
        "hermes" => 0xc3a6ff,
        "pi" => 0x7cc7b8,
        _ => 0x9aa3ae,
    }
}
