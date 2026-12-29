//! xterm modes and status requests missing from Alacritty events.
//! Use VTE framing so split escapes and control strings stay intact.
use alacritty_terminal::vte::{Params, Perform};

#[derive(Default)]
pub(super) struct Protocol {
    pub mouse: u16,
    pub encoding: u16,
    pub rows: u16,
    margins: Option<(u16, u16)>,
    protected: bool,
    request: Option<Vec<u8>>,
    pub status: Option<Vec<u8>>,
}

impl Protocol {
    pub fn resize(&mut self, rows: u16) {
        self.rows = rows;
        self.margins = None;
    }
    pub fn response(&self, query: &[u8], style: u8) -> String {
        let value = match query {
            b"r" => {
                let (top, bottom) = self.margins.unwrap_or((1, self.rows));
                format!("{top};{bottom}r")
            }
            b"m" => "0m".into(),
            b" q" => format!("{style} q"),
            b"\"p" => "61;1\"p".into(),
            b"\"q" => format!("{}\"q", u8::from(self.protected)),
            _ => return "\x1bP0$r\x1b\\".into(),
        };
        format!("\x1bP1$r{value}\x1b\\")
    }
}

impl Perform for Protocol {
    fn esc_dispatch(&mut self, ints: &[u8], ignore: bool, byte: u8) {
        if !ignore && ints.is_empty() && byte == b'c' {
            *self = Self {
                rows: self.rows,
                ..Default::default()
            };
        }
    }

    fn csi_dispatch(&mut self, params: &Params, ints: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        let mut values = params.iter().map(|v| v[0]);
        match (ints, action) {
            (b"?", 'h' | 'l') => {
                for n in values {
                    let mode = if action == 'h' { n } else { 0 };
                    match n {
                        9 | 1000 | 1002 | 1003 => self.mouse = mode,
                        1006 | 1016 => self.encoding = mode,
                        _ => {}
                    }
                }
            }
            (b"", 'r') => {
                let top = values.next().unwrap_or(1).max(1);
                let bottom = values
                    .next()
                    .filter(|v| *v != 0)
                    .unwrap_or(self.rows)
                    .min(self.rows);
                if top < bottom {
                    self.margins = Some((top, bottom));
                }
            }
            (b"\"", 'q') => self.protected = values.next() == Some(1),
            (b"!", 'p') => {
                self.protected = false;
                self.margins = None;
            }
            _ => {}
        }
    }

    fn hook(&mut self, _: &Params, ints: &[u8], ignore: bool, action: char) {
        self.request = (!ignore && ints == b"$" && action == 'q').then(Vec::new);
    }
    fn put(&mut self, b: u8) {
        // Two bytes identify all supported requests. A third marks an unknown one.
        if let Some(q) = &mut self.request
            && q.len() < 3
        {
            q.push(b);
        }
    }
    fn unhook(&mut self) {
        self.status = self.request.take();
    }
    fn terminated(&self) -> bool {
        self.status.is_some()
    }
}
