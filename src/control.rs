use anyhow::{Result, bail};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct Control(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    cancelled: bool,
    writing: bool,
}

impl Control {
    pub fn cancel(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        if !state.writing {
            state.cancelled = true;
            return true;
        }
        false
    }

    pub fn check(&self) -> Result<()> {
        if self.0.lock().unwrap().cancelled {
            bail!("操作已取消");
        }
        Ok(())
    }

    pub fn begin_writing(&self) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.cancelled {
            bail!("操作已取消");
        }
        state.writing = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_and_writing_are_mutually_exclusive() {
        let control = Control::default();
        control.cancel();
        assert!(control.begin_writing().is_err());
        let control = Control::default();
        control.begin_writing().unwrap();
        control.cancel();
        assert!(control.check().is_ok());
    }
}
