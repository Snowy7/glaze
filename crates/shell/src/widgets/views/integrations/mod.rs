//! Integration faces use the public kit directly. No provider reads or side effects in a view.
pub(crate) mod calendar;
pub(crate) mod custom;
#[cfg(test)]
mod custom_tests;

#[cfg(test)]
mod obs_plugin_tests;
