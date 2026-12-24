//! Decides which files a request changes, so `Side` can refuse a stranger.

use crate::side::Result;

/// What a request does to the files of the account.
#[derive(Clone, Copy, Debug)]
pub enum Effect {
    Reads,
    /// Changes the files that these places name. Every place must be there.
    Changes(&'static [Place]),
    /// Goes on with a `tus` upload that this run began.
    Continues,
}

/// A field with file ids. `{}` stands for the id in the path.
#[derive(Clone, Copy, Debug)]
pub enum Place {
    /// The folder of the comparison, or a folder below it.
    Into(&'static str),
    /// Only something below the folder of the comparison.
    Below(&'static str),
    /// Only something in the trash that this run deleted.
    Trashed(&'static str),
}

/// A shape of a request that the comparison may send, and what it does.
pub type Allowed = (&'static str, &'static str, Effect);

/// Fields that never name a file.
const HARMLESS: [&str; 8] = [
    "name",
    "partial_delete",
    "skip_nonexistents",
    "skip_owner_check",
    "skip_trash",
    "sort_by",
    "time",
    "watched",
];

impl Place {
    fn field(self) -> &'static str {
        match self {
            Self::Into(field) | Self::Below(field) | Self::Trashed(field) => field,
        }
    }
}

/// Lists every file that a request names, with the place that names it.
pub fn named(
    places: &'static [Place],
    (shape, path): (&str, &str),
    query: &str,
    form: &str,
) -> Result<Vec<(Place, u64)>> {
    let in_path = shape
        .split('/')
        .zip(path.split('/'))
        .filter(|(expected, _)| expected.starts_with('{'))
        .map(|(_, part)| ("{}", part));
    let fields = [query, form]
        .into_iter()
        .flat_map(|text| text.split('&'))
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")));
    let mut files = Vec::new();
    for (name, value) in in_path.chain(fields) {
        match places.iter().find(|place| place.field() == name) {
            Some(place) => {
                for id in value.split(',') {
                    let id = id.parse().map_err(|_| format!("{name} is not a file id"))?;
                    files.push((*place, id));
                }
            }
            None if HARMLESS.contains(&name) => {}
            None => return Err(format!("{name} can name a file").into()),
        }
    }
    for place in places {
        let field = place.field();
        if !files.iter().any(|(known, _)| known.field() == field) {
            return Err(format!("the request has no {field}").into());
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVE: &[Place] = &[Place::Below("file_ids"), Place::Into("parent_id")];

    #[test]
    fn finds_every_file_that_a_request_names() {
        let ids = |places, paths, query, form| -> Vec<u64> {
            let files = named(places, paths, query, form).unwrap();
            files.into_iter().map(|(_, id)| id).collect()
        };
        let plain = ("/move", "/move");
        assert_eq!(ids(MOVE, plain, "", "file_ids=1,2&parent_id=3"), [1, 2, 3]);
        assert_eq!(
            ids(MOVE, plain, "parent_id=4", "file_ids=1&parent_id=3"),
            [4, 1, 3]
        );
        let path = ("/files/{}/delete", "/files/7/delete");
        assert_eq!(ids(&[Place::Below("{}")], path, "", "time=1"), [7]);
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let plain = ("/move", "/move");
        for (query, form) in [
            ("", ""),
            ("", "file_ids=1"),
            ("", "parent_id=1"),
            ("", "file_ids=&parent_id=1"),
            ("", "file_ids=1%2C2&parent_id=1"),
            ("", "file_ids=-1&parent_id=1"),
            ("", "file_ids=1&parent_id=1&cursor=x"),
            ("cursor=x", "file_ids=1&parent_id=1"),
            ("", "file_ids=1&parent_id=1&file%5Fids=2"),
        ] {
            assert!(named(MOVE, plain, query, form).is_err(), "{query} {form}");
        }
        let path = ("/files/{}/delete", "/files/x/delete");
        assert!(named(&[Place::Below("{}")], path, "", "").is_err());
    }
}
