use crate::{ActivityLog, Browser, Result};
pub(crate) use gennie_browser::routines::ExecutionOptions;
use gennie_mcp::CallContext;
use serde_json::Value;

pub(crate) use gennie_browser::routines::BROWSER_API;

pub(crate) fn execute(
    browser: &Browser,
    origin: &str,
    source: &str,
    args: Value,
    context: CallContext,
    options: ExecutionOptions,
    activity: Option<&ActivityLog>,
) -> Result<gennie_browser::routines::Execution> {
    let mut log = |message: &str| {
        if let Some(activity) = activity {
            activity.record("Navegador", message);
            let mut parts = message.splitn(3, " · ");
            let operation = parts.by_ref().take(2).collect::<Vec<_>>().join(" · ");
            if let Some(detail) = parts.next() {
                activity.detail("Navegador", &operation, detail);
            } else {
                activity.observe("Navegador", &operation);
            }
        }
    };
    gennie_browser::routines::execute(
        &browser.routine_controller(),
        origin,
        source,
        args,
        context,
        options,
        activity.map(|_| &mut log as &mut dyn FnMut(&str)),
    )
}
