//! Canonical asynchronous load-state container and stale-while-revalidate helpers.

/// One read a page makes, with its answer or its error.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Load<T, E = String> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(E),
}

impl<T, E> Load<T, E> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    /// Transitions to `Loading` unless `Ready` data is already on screen.
    pub fn mark_loading(&mut self) {
        if !matches!(self, Self::Ready(_)) {
            *self = Self::Loading;
        }
    }

    /// Keeps previously loaded `Ready(T)` data when a transient refresh returns `Err`,
    /// replacing only an empty, loading, or failed slot with the new error.
    pub fn keep_loaded<F: Into<E>>(self, read: Result<T, F>) -> Self {
        match (self, read) {
            (_, Ok(value)) => Self::Ready(value),
            (Self::Ready(value), Err(_)) => Self::Ready(value),
            (_, Err(err)) => Self::Failed(err.into()),
        }
    }
}

impl<T> Load<T, String> {
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(message) => Some(message),
            _ => None,
        }
    }
}

/// Keeps a previously loaded `Ok(T)` value when a transient refresh returns `Err`, replacing
/// only an empty or failed slot with the new error.
pub fn keep_loaded<T>(
    previous: Option<Result<T, String>>,
    read: Result<T, String>,
) -> Option<Result<T, String>> {
    match (previous, read) {
        (_, Ok(value)) => Some(Ok(value)),
        (Some(Ok(value)), Err(_)) => Some(Ok(value)),
        (_, Err(err)) => Some(Err(err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_keep_loaded_preserves_ready_and_surfaces_initial_errors() {
        let idle: Load<u32> = Load::Idle;
        assert_eq!(
            idle.keep_loaded(Err("offline")),
            Load::Failed("offline".into())
        );

        let ready: Load<u32> = Load::Ready(42);
        assert_eq!(ready.keep_loaded(Err("transient")), Load::Ready(42));
        assert_eq!(
            Load::<u32>::Ready(42).keep_loaded(Ok::<_, String>(99)),
            Load::Ready(99)
        );
    }

    #[test]
    fn option_keep_loaded_preserves_previous_ok() {
        assert_eq!(keep_loaded(Some(Ok(1)), Err("boom".into())), Some(Ok(1)));
        assert_eq!(
            keep_loaded::<i32>(None, Err("boom".into())),
            Some(Err("boom".into()))
        );
    }
}
