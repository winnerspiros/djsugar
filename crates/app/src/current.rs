//! What the system may make anew while the app runs, such as Android's activity: whoever asks is given the latest one
//! made, never one already gone.

use std::sync::{Mutex, PoisonError};

/// The latest of a thing made anew now and then. A `OnceLock` kept the first: an activity the system made anew in the
/// same process was then reached through the one it had destroyed, its folders and Java object included.
pub(crate) struct Latest<T>(Mutex<Option<T>>);

impl<T: Clone> Latest<T> {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub(crate) fn set(&self, value: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }

    pub(crate) fn get(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::Latest;

    #[test]
    fn an_activity_made_anew_is_the_one_the_app_reaches() {
        static ACTIVITY: Latest<&str> = Latest::new();
        assert_eq!(ACTIVITY.get(), None);
        ACTIVITY.set("first");
        ACTIVITY.set("made anew");
        assert_eq!(ACTIVITY.get(), Some("made anew"));
    }
}
