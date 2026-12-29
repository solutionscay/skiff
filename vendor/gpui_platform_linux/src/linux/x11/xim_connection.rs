//! Keep the XIM property pool bounded, as Xlib does. zed-xim 0.3 interns
//! `_XIM_DATA_<sequence>` for each property transfer. In IBus 1.5.32,
//! `_Xi18nSetPropertyOffset` grows the capacity without allocating the
//! extra entries. The 22nd distinct property writes past the allocation.
//!
//! Apply the pool only to the XIM client. The transport still appends each
//! packet and sends its length, so queued packets can share a property.

use std::{io::IoSlice, mem::ManuallyDrop, rc::Rc};
use x11rb::{
    connection::{
        BufWithFds, Connection, DiscardMode, RawEventAndSeqNumber, ReplyOrError, RequestConnection,
        RequestKind, SequenceNumber,
    },
    cookie::{Cookie, CookieWithFds, VoidCookie},
    errors::{ConnectionError, ParseError, ReplyOrIdError},
    protocol::{
        Event,
        xproto::{self, ConnectionExt, Setup},
    },
    utils::RawFdContainer,
    x11_utils::{ExtensionInformation, TryParse, TryParseFd, X11Error},
    xcb_ffi::XCBConnection,
};
use xim::x11rb::HasConnection;

pub(crate) struct XimConnection(pub(crate) Rc<XCBConnection>);

impl HasConnection for XimConnection {
    type Connection = Self;

    fn conn(&self) -> &Self {
        self
    }
}

const XIM_PROPERTY_COUNT: u16 = 21;

fn property_slot(bufs: &[IoSlice<'_>]) -> Option<u16> {
    // x11rb serializes InternAtom as header, name, padding.
    let [header, name, _] = bufs else { return None };
    if !header.starts_with(&[xproto::INTERN_ATOM_REQUEST, 0]) {
        return None;
    }
    let suffix = name.strip_prefix(b"_XIM_DATA_")?;
    let sequence = std::str::from_utf8(suffix).ok()?.parse::<u16>().ok()?;
    (sequence >= XIM_PROPERTY_COUNT).then_some(sequence % XIM_PROPERTY_COUNT)
}

impl RequestConnection for XimConnection {
    type Buf = <XCBConnection as RequestConnection>::Buf;

    // Transfer each sequence to a cookie on this adapter. Dropping the
    // original cookie would discard the reply on the shared connection.
    fn send_request_with_reply<R: TryParse>(
        &self,
        bufs: &[IoSlice<'_>],
        fds: Vec<RawFdContainer>,
    ) -> Result<Cookie<'_, Self, R>, ConnectionError> {
        let sequence = if let Some(slot) = property_slot(bufs) {
            let name = format!("_XIM_DATA_{slot}");
            ManuallyDrop::new(self.0.intern_atom(false, name.as_bytes())?).sequence_number()
        } else {
            ManuallyDrop::new(self.0.send_request_with_reply::<R>(bufs, fds)?).sequence_number()
        };
        Ok(Cookie::new(self, sequence))
    }

    fn send_request_with_reply_with_fds<R: TryParseFd>(
        &self,
        bufs: &[IoSlice<'_>],
        fds: Vec<RawFdContainer>,
    ) -> Result<CookieWithFds<'_, Self, R>, ConnectionError> {
        let cookie = ManuallyDrop::new(self.0.send_request_with_reply_with_fds::<R>(bufs, fds)?);
        Ok(CookieWithFds::new(self, cookie.sequence_number()))
    }

    fn send_request_without_reply(
        &self,
        bufs: &[IoSlice<'_>],
        fds: Vec<RawFdContainer>,
    ) -> Result<VoidCookie<'_, Self>, ConnectionError> {
        let cookie = ManuallyDrop::new(self.0.send_request_without_reply(bufs, fds)?);
        Ok(VoidCookie::new(self, cookie.sequence_number()))
    }

    fn discard_reply(&self, sequence: SequenceNumber, kind: RequestKind, mode: DiscardMode) {
        self.0.discard_reply(sequence, kind, mode)
    }
    fn prefetch_extension_information(&self, name: &'static str) -> Result<(), ConnectionError> {
        self.0.prefetch_extension_information(name)
    }
    fn extension_information(
        &self,
        name: &'static str,
    ) -> Result<Option<ExtensionInformation>, ConnectionError> {
        self.0.extension_information(name)
    }
    fn wait_for_reply_or_raw_error(
        &self,
        sequence: SequenceNumber,
    ) -> Result<ReplyOrError<Self::Buf>, ConnectionError> {
        self.0.wait_for_reply_or_raw_error(sequence)
    }
    fn wait_for_reply(
        &self,
        sequence: SequenceNumber,
    ) -> Result<Option<Self::Buf>, ConnectionError> {
        self.0.wait_for_reply(sequence)
    }
    fn wait_for_reply_with_fds_raw(
        &self,
        sequence: SequenceNumber,
    ) -> Result<ReplyOrError<BufWithFds<Self::Buf>, Self::Buf>, ConnectionError> {
        self.0.wait_for_reply_with_fds_raw(sequence)
    }
    fn check_for_raw_error(
        &self,
        sequence: SequenceNumber,
    ) -> Result<Option<Self::Buf>, ConnectionError> {
        self.0.check_for_raw_error(sequence)
    }
    fn prefetch_maximum_request_bytes(&self) {
        self.0.prefetch_maximum_request_bytes()
    }
    fn maximum_request_bytes(&self) -> usize {
        self.0.maximum_request_bytes()
    }
    fn parse_error(&self, error: &[u8]) -> Result<X11Error, ParseError> {
        self.0.parse_error(error)
    }
    fn parse_event(&self, event: &[u8]) -> Result<Event, ParseError> {
        self.0.parse_event(event)
    }
}

impl Connection for XimConnection {
    fn wait_for_raw_event_with_sequence(
        &self,
    ) -> Result<RawEventAndSeqNumber<Self::Buf>, ConnectionError> {
        self.0.wait_for_raw_event_with_sequence()
    }
    fn poll_for_raw_event_with_sequence(
        &self,
    ) -> Result<Option<RawEventAndSeqNumber<Self::Buf>>, ConnectionError> {
        self.0.poll_for_raw_event_with_sequence()
    }
    fn flush(&self) -> Result<(), ConnectionError> {
        self.0.flush()
    }
    fn setup(&self) -> &Setup {
        self.0.setup()
    }
    fn generate_id(&self) -> Result<u32, ReplyOrIdError> {
        self.0.generate_id()
    }
}
