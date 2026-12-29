pub mod expr;
pub mod external;
pub mod scope;
pub mod types;

pub use expr::{evaluate, expand_caption, resolve_attr};
#[allow(deprecated)]
pub use expr::resolve_attr_no_ref;
pub use external::{
    externalizable_root_names, externalizable_root_params, filter_external_params,
    is_direct_param_value,
};
pub use scope::ParamScope;
pub use types::Value;
