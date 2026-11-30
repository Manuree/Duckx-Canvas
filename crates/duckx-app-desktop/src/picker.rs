//! Native file picker results. Pickers stay native on every OS; this only makes a
//! failed picker (for example a missing XDG desktop portal on Linux) visible instead
//! of looking like a cancel.

use std::fmt::Display;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PickerOutcome<T> {
    Picked(T),
    Cancelled,
    Failed(String),
}

impl<T> PickerOutcome<T> {
    /// Maps a picked value; `None` from `f` (such as an empty path list) is a cancel.
    pub(crate) fn map_picked<U>(self, f: impl FnOnce(T) -> Option<U>) -> PickerOutcome<U> {
        match self {
            PickerOutcome::Picked(value) => {
                f(value).map_or(PickerOutcome::Cancelled, PickerOutcome::Picked)
            }
            PickerOutcome::Cancelled => PickerOutcome::Cancelled,
            PickerOutcome::Failed(message) => PickerOutcome::Failed(message),
        }
    }
}

/// Flattens `rx.await` from `prompt_for_paths` / `prompt_for_new_path`.
/// A dropped channel counts as a cancel; a platform error becomes [`PickerOutcome::Failed`].
pub(crate) fn picker_outcome<T, E: Display, C>(
    result: Result<Result<Option<T>, E>, C>,
) -> PickerOutcome<T> {
    match result {
        Ok(Ok(Some(value))) => PickerOutcome::Picked(value),
        Ok(Ok(None)) | Err(_) => PickerOutcome::Cancelled,
        Ok(Err(err)) => PickerOutcome::Failed(format!("Couldn't open the file dialog: {err:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_case() {
        let picked: Result<Result<Option<u8>, String>, ()> = Ok(Ok(Some(3)));
        assert_eq!(picker_outcome(picked), PickerOutcome::Picked(3));
        let none: Result<Result<Option<u8>, String>, ()> = Ok(Ok(None));
        assert_eq!(picker_outcome(none), PickerOutcome::Cancelled);
        let dropped: Result<Result<Option<u8>, String>, ()> = Err(());
        assert_eq!(picker_outcome(dropped), PickerOutcome::Cancelled);
        let failed: Result<Result<Option<u8>, String>, ()> = Ok(Err("portal missing".into()));
        assert_eq!(
            picker_outcome(failed),
            PickerOutcome::Failed("Couldn't open the file dialog: portal missing".into())
        );
    }

    #[test]
    fn map_picked_treats_empty_as_cancel() {
        let empty: PickerOutcome<Vec<u8>> = PickerOutcome::Picked(vec![]);
        assert_eq!(
            empty.map_picked(|v| v.into_iter().next()),
            PickerOutcome::Cancelled
        );
        let one = PickerOutcome::Picked(vec![4u8]);
        assert_eq!(
            one.map_picked(|v| v.into_iter().next()),
            PickerOutcome::Picked(4)
        );
        let failed: PickerOutcome<Vec<u8>> = PickerOutcome::Failed("x".into());
        assert_eq!(
            failed.map_picked(|v| v.into_iter().next()),
            PickerOutcome::Failed("x".into())
        );
    }
}
