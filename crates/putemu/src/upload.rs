use axum::body::{BodyDataStream, Bytes};
use axum::http::{HeaderMap, HeaderName, header};
use futures_util::{Stream, StreamExt, stream};
use multer::{Constraints, Multipart, SizeLimit};

use crate::api::{ApiError, check_access};
use crate::area::uploads::{STORED_BYTES, Turn, Uploads};
use crate::fault::{Chosen, end_connection};
use crate::operation::{Method, Operation, PathValues, Values};
use crate::server::{Host, Left};
use crate::world::Life;

/// For the names and texts around the file.
const TEXT_LIMIT: usize = 16 * 1024;
const FIELD_LIMIT: usize = 20;
/// The parser keeps everything before a part starts, so a form without its boundary needs it.
const FORM_LIMIT: u64 = STORED_BYTES as u64 + 1024 * 1024;
/// After a refused upload, for a client that hears nothing until it has sent everything.
const DISCARD_LIMIT: usize = 1024 * 1024 * 1024;

/// Why an upload has no end.
pub enum Stopped {
    Refused(ApiError),
    Left,
}

/// The bytes that arrived so far. The bytes of a form go away with this value, if no file
/// took them. A `tus` upload stays, so its client can come back.
pub struct Unfinished<'a> {
    host: &'a Host,
    life: &'a Life,
    turn: Turn,
}

impl<'a> Unfinished<'a> {
    fn new(
        host: &'a Host,
        life: &'a Life,
        begin: impl FnOnce(&mut Uploads) -> Result<Turn, ApiError>,
    ) -> Result<Self, Stopped> {
        let mut world = host.enter(life).ok_or_else(reset)?;
        let turn = begin(&mut world.state.uploads).map_err(Stopped::Refused)?;
        Ok(Self { host, life, turn })
    }

    pub fn turn(&self) -> Turn {
        self.turn
    }

    fn store(&self, piece: &[u8]) -> Result<(), Stopped> {
        let mut world = self.host.enter(self.life).ok_or_else(reset)?;
        let stored = world.state.store(self.turn, piece);
        stored.map_err(Stopped::Refused)
    }
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(mut world) = self.host.enter(self.life) {
            world.state.uploads.leave(self.turn.id);
        }
    }
}

fn reset() -> Stopped {
    Stopped::Refused(ApiError::reset())
}

/// Reads the form of an upload. The file goes to the world piece by piece, and the other
/// fields come back as text.
pub async fn receive<'a>(
    host: &'a Host,
    life: &'a Life,
    (operation, path): (&Operation, &PathValues),
    token: Option<&str>,
    headers: &HeaderMap,
    body: &mut BodyDataStream,
    fault: &mut Option<Chosen>,
) -> Result<(Values, Unfinished<'a>), Stopped> {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let boundary = multer::parse_boundary(text(header::CONTENT_TYPE).unwrap_or_default());
    let length = text(header::CONTENT_LENGTH).and_then(|length| length.parse().ok());
    {
        let world = host.enter(life).ok_or_else(reset)?;
        let session = token.and_then(|token| world.session(token));
        check_access(operation, session.as_ref()).map_err(Stopped::Refused)?;
    }
    let end = fault.as_mut().and_then(|fault| fault.end_of_upload(length));
    let mut pieces = std::pin::pin!(pieces(body, end, fault).fuse());
    let is_tus = text(header::CONTENT_TYPE) == Some("application/offset+octet-stream");
    let received = match boundary {
        _ if operation.method == Method::Patch && is_tus => {
            let upload = path.text.first().map_or("", String::as_str);
            let offset = text(HeaderName::from_static("upload-offset"));
            let offset = offset.and_then(|offset| offset.parse().ok());
            read_rest(host, life, (upload, offset), &mut pieces).await
        }
        Ok(boundary) if operation.method == Method::Post => {
            let limit = SizeLimit::new().whole_stream(FORM_LIMIT);
            let limit = Constraints::new().size_limit(limit);
            let form = Multipart::with_constraints(&mut pieces, boundary, limit);
            read_form(host, life, form).await
        }
        _ => {
            let message = "putemu does not know this type of upload";
            Err(Stopped::Refused(ApiError::unknown(message.to_owned())))
        }
    };
    // A fault can still end the rest.
    discard(pieces).await.map_err(|Left| Stopped::Left)?;
    received
}

/// Reads the bytes that a `tus` client sends from an offset on.
async fn read_rest<'a>(
    host: &'a Host,
    life: &'a Life,
    (upload, offset): (&str, Option<usize>),
    pieces: &mut (impl Stream<Item = Result<Bytes, axum::Error>> + Unpin),
) -> Result<(Values, Unfinished<'a>), Stopped> {
    let unfinished = Unfinished::new(host, life, |uploads| uploads.resume(upload, offset))?;
    while let Some(piece) = pieces.next().await {
        unfinished.store(&piece.map_err(|_| Stopped::Left)?)?;
    }
    Ok((Values::new(), unfinished))
}

async fn read_form<'a>(
    host: &'a Host,
    life: &'a Life,
    mut form: Multipart<'_>,
) -> Result<(Values, Unfinished<'a>), Stopped> {
    let unfinished = Unfinished::new(host, life, |uploads| Ok(uploads.begin()))?;
    let mut fields = Values::new();
    let mut text_length = 0;
    while let Some(mut field) = form.next_field().await.map_err(broken)? {
        let name = field.name().unwrap_or_default().to_owned();
        let is_file = name == "file";
        let mut text = Vec::new();
        if is_file {
            text.extend(field.file_name().unwrap_or_default().bytes());
        }
        while let Some(piece) = field.chunk().await.map_err(broken)? {
            if is_file {
                unfinished.store(&piece)?;
            } else {
                text.extend_from_slice(&piece);
                text_length += piece.len();
            }
            if text_length > TEXT_LIMIT {
                return Err(too_much());
            }
        }
        let text = String::from_utf8_lossy(&text).into_owned();
        if fields.insert(name, text).is_some() {
            let message = "putemu reads each field of an upload only once";
            return Err(Stopped::Refused(ApiError::unknown(message.to_owned())));
        }
        if fields.len() > FIELD_LIMIT {
            return Err(too_much());
        }
    }
    Ok((fields, unfinished))
}

fn too_much() -> Stopped {
    let message = "The form of the upload is too large";
    Stopped::Refused(ApiError::new(413, "PUTEMU_TOO_LARGE", message))
}

fn broken(error: multer::Error) -> Stopped {
    match error {
        multer::Error::StreamReadFailed(_) => Stopped::Left,
        multer::Error::StreamSizeExceeded { .. } => too_much(),
        _ => Stopped::Refused(ApiError::not_understood(400, "BadRequest")),
    }
}

/// The body of a request. A fault can end the connection after some bytes.
fn pieces(
    body: &mut BodyDataStream,
    end: Option<usize>,
    fault: &mut Option<Chosen>,
) -> impl Stream<Item = Result<Bytes, axum::Error>> + Send {
    stream::unfold((body, end, fault), |(body, end, fault)| async move {
        if end == Some(0) {
            if let Some(fault) = fault {
                fault.act();
            }
            end_connection();
        }
        let mut piece = match body.next().await? {
            Ok(piece) => piece,
            Err(error) => return Some((Err(error), (body, end, fault))),
        };
        let end = end.map(|end| {
            piece.truncate(end);
            end - piece.len()
        });
        Some((Ok(piece), (body, end, fault)))
    })
}

/// Reads what is left of a body and forgets it.
pub async fn discard<E>(
    mut body: impl Stream<Item = Result<Bytes, E>> + Unpin,
) -> Result<(), Left> {
    let mut length = 0;
    while let Some(piece) = body.next().await {
        length += piece.map_err(|_| Left)?.len();
        if length > DISCARD_LIMIT {
            break;
        }
    }
    Ok(())
}
