//! Generate Rust code from WADL files

use crate::ast::*;
use std::collections::HashMap;
use url::Url;

/// MIME type for XHTML
pub const XHTML_MIME_TYPE: &str = "application/xhtml+xml";

#[allow(missing_docs)]
pub enum ParamContainer<'a> {
    Request(&'a Method, &'a Request),
    Response(&'a Method, &'a Response),
    Representation(&'a RepresentationDef),
    /// A representation defined inline in the request of a method
    RequestRepresentation(&'a Method, &'a RepresentationDef),
}

/// Convert wadl names (with dashes) to camel-case Rust names
pub fn camel_case_name(name: &str) -> String {
    let mut it = name.chars().peekable();
    let mut result = String::new();
    // Uppercase the first letter
    if let Some(c) = it.next() {
        result.push_str(&c.to_uppercase().collect::<String>());
    }
    while it.peek().is_some() {
        let c = it.next().unwrap();
        if c == '_' || c == '-' {
            if let Some(next) = it.next() {
                result.push_str(&next.to_uppercase().collect::<String>());
            }
        } else {
            result.push(c);
        }
    }
    result
}

/// Convert wadl names (with dashes) to snake-case Rust names
pub fn snake_case_name(name: &str) -> String {
    let mut name = name.to_string();
    name = name.replace('-', "_");
    let mut result = String::new();
    let mut prev_upper = false;

    for c in name.chars() {
        if c.is_uppercase() {
            if !result.is_empty() && !prev_upper && !result.ends_with('_') {
                result.push('_');
            }
            result.push_str(&c.to_lowercase().to_string());
            prev_upper = true;
        } else {
            result.push(c);
            prev_upper = false;
        }
    }
    result
}

fn strip_code_examples(input: String) -> String {
    let mut in_example = false;
    input
        .lines()
        .filter(|line| {
            if !in_example && (line.starts_with("```python") || *line == "```") {
                in_example = true;
                false
            } else if line.starts_with("```") {
                in_example = false;
                false
            } else {
                !in_example
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Format the given `Doc` object into a string.
///
/// # Arguments
/// * `input` - The `Doc` object to format.
/// * `config` - The configuration to use.
///
/// # Returns
/// The formatted string.
fn format_doc(input: &Doc, config: &Config) -> String {
    match input.xmlns.as_ref().map(|x| x.as_str()) {
        Some("http://www.w3.org/1999/xhtml") => {
            let mut text = html2md::parse_html(&input.content);
            if config.strip_code_examples {
                text = strip_code_examples(text);
            }
            text.lines().collect::<Vec<_>>().join("\n")
        }
        Some(xmlns) => {
            log::warn!("Unknown xmlns: {}", xmlns);
            input.content.lines().collect::<Vec<_>>().join("\n")
        }
        None => input.content.lines().collect::<Vec<_>>().join("\n"),
    }
}

/// Generate a docstring from the given `Doc` object.
///
/// # Arguments
/// * `input` - The `Doc` object to generate the docstring from.
/// * `indent` - The indentation level to use.
/// * `config` - The configuration to use.
///
/// # Returns
/// A vector of strings, each representing a line of the docstring.
pub fn generate_doc(input: &Doc, indent: usize, config: &Config) -> Vec<String> {
    let mut lines: Vec<String> = vec![];

    if let Some(title) = input.title.as_ref() {
        lines.extend(vec![format!("/// # {}\n", title), "///\n".to_string()]);
    }

    let mut text = format_doc(input, config);

    if let Some(reformat_docstring) = config.reformat_docstring.as_ref() {
        text = reformat_docstring(&text);
    }

    lines.extend(
        text.lines()
            .map(|line| format!("///{}{}\n", if line.is_empty() { "" } else { " " }, line)),
    );
    lines
        .into_iter()
        .map(|line| format!("{:indent$}{}", "", line, indent = indent * 4))
        .collect()
}

fn generate_resource_type_ref_accessors(
    field_name: &str,
    input: &ResourceTypeRef,
    param: &Param,
    config: &Config,
    container: Option<&ParamContainer>,
) -> Vec<String> {
    let mut lines = vec![];
    if let Some(id) = input.id() {
        let deprecated = config
            .deprecated_param
            .as_ref()
            .map(|x| x(param))
            .unwrap_or(false);
        if let Some(doc) = param.doc.as_ref() {
            lines.extend(generate_doc(doc, 1, config));
        } else {
            // Generate default getter documentation
            lines.push(format!("    /// Get the {} value.\n", param.name));
        }
        let field_type = camel_case_name(id);
        let mut ret_type = field_type.to_string();
        let map_fn = if let Some((map_type, map_fn)) = config
            .map_type_for_accessor
            .as_ref()
            .and_then(|x| x(field_type.as_str()))
        {
            ret_type = map_type;
            Some(map_fn)
        } else {
            None
        };
        if config.nillable_in(container, param) {
            ret_type = format!("Option<{}>", ret_type);
        }
        let accessor_name = if let Some(rename_fn) = config.param_accessor_rename.as_ref() {
            rename_fn(param.name.as_str(), ret_type.as_str())
        } else {
            None
        }
        .unwrap_or_else(|| field_name.to_string());

        let visibility = config
            .accessor_visibility
            .as_ref()
            .and_then(|x| x(accessor_name.as_str(), field_type.as_str()))
            .unwrap_or_else(|| "pub".to_string());
        if deprecated {
            lines.push("    #[deprecated]".to_string());
        }
        lines.push(format!(
            "    {}fn {}(&self) -> {} {{\n",
            if visibility.is_empty() {
                "".to_string()
            } else {
                format!("{} ", visibility)
            },
            accessor_name,
            ret_type
        ));
        if !config.nillable_in(container, param) {
            if let Some(map_fn) = map_fn {
                lines.push(format!(
                    "        {}({}(self.{}.clone())\n",
                    map_fn, field_type, field_name
                ));
            } else {
                lines.push(format!(
                    "        {}(self.{}.clone())\n",
                    field_type, field_name
                ));
            }
        } else {
            lines.push(format!(
                "        self.{}.as_ref().map(|x| {}(x.clone())){}\n",
                field_name,
                field_type,
                if let Some(map_fn) = map_fn {
                    format!(".map({})", map_fn)
                } else {
                    "".to_string()
                }
            ));
        }
        lines.push("    }\n".to_string());
        lines.push("\n".to_string());

        if deprecated {
            lines.push("    #[deprecated]".to_string());
        }

        // Add setter documentation
        lines.push(format!("    /// Set the {} value.\n", param.name));

        lines.push(format!(
            "    {}fn set_{}(&mut self, value: {}) {{\n",
            if visibility.is_empty() {
                "".to_string()
            } else {
                format!("{} ", visibility)
            },
            accessor_name,
            ret_type
        ));

        if !config.nillable_in(container, param) {
            lines.push(format!(
                "        self.{} = value.url().clone();\n",
                field_name
            ));
        } else {
            lines.push(format!(
                "        self.{} = value.map(|x| x.url().clone());\n",
                field_name
            ));
        }
        lines.push("    }\n".to_string());

        if let Some(extend_accessor) = config.extend_accessor.as_ref() {
            lines.extend(extend_accessor(
                param,
                accessor_name.as_str(),
                ret_type.as_str(),
                config,
            ));
        }
    }
    lines
}

fn generate_representation(
    input: &RepresentationDef,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines = vec![];
    if input.media_type == Some(mime::APPLICATION_JSON) {
        lines.extend(generate_representation_struct_json(
            input,
            config,
            options_names,
        ));
    } else {
        panic!("Unknown media type: {:?}", input.media_type);
    }

    let name = input.id.as_ref().unwrap().as_str();
    let name = camel_case_name(name);

    lines.push(format!("impl {} {{\n", name));

    for param in &input.params {
        // Check if this param was filtered out
        if let Some(filter) = config.filter_param.as_ref() {
            if !filter(param) {
                continue;
            }
        }

        let field_name = snake_case_name(param.name.as_str());
        // We expect to support multiple types here in the future
        for link in &param.links {
            if let Some(r) = link.resource_type.as_ref() {
                lines.extend(generate_resource_type_ref_accessors(
                    &field_name,
                    r,
                    param,
                    config,
                    Some(&ParamContainer::Representation(input)),
                ));
            }
        }
    }

    lines.push("}\n".to_string());
    lines.push("\n".to_string());

    if let Some(generate) = config.generate_representation_traits.as_ref() {
        lines.extend(generate(input, name.as_str(), input, config).unwrap_or(vec![]));
    }

    lines
}

/// Generate the Rust type for a representation
fn resource_type_rust_type(r: &ResourceTypeRef) -> String {
    if let Some(id) = r.id() {
        camel_case_name(id)
    } else {
        "url::Url".to_string()
    }
}

fn simple_type_rust_type(
    container: &ParamContainer,
    param: &Param,
    config: &Config,
) -> (String, Vec<String>) {
    let default_type = TypeName {
        namespace: None,
        name: "string".to_string(),
    };
    let type_name = param.r#type.as_ref().unwrap_or(&default_type);

    // A type in a namespace mapped to a Rust module was picked explicitly, so it wins over
    // override_type_name.
    if let Some(module) = type_name
        .namespace
        .as_ref()
        .and_then(|ns| config.type_namespaces.get(ns))
    {
        return (format!("{}::{}", module, type_name.name), vec![]);
    }

    if let Some(tn) = config
        .override_type_name
        .as_ref()
        .and_then(|override_name| override_name(container, &type_name.to_string(), param, config))
    {
        return (tn, vec![]);
    }

    if type_name
        .namespace
        .as_deref()
        .is_some_and(|ns| ns != XSD_NS)
    {
        panic!("Unknown type {} for param {}", type_name, param.name);
    }

    // A type containing `::` is a fully-qualified Rust path (e.g. supplied
    // via a fixup), not a WADL/XSD type with a namespace prefix. Pass it
    // through verbatim so callers can map a param onto an arbitrary type.
    if type_name.namespace.is_none() && type_name.name.contains("::") {
        return (type_name.name.clone(), vec![]);
    }

    let rust_type = match type_name.name.as_str() {
        "date" => "chrono::NaiveDate",
        "dateTime" => "chrono::DateTime<chrono::Utc>",
        "time" => "chrono::NaiveTime",
        "string" | "normalizedString" | "token" | "language" | "Name" | "NCName" | "NMTOKEN"
        | "ID" | "IDREF" | "ENTITY" => "String",
        "anyURI" => "url::Url",
        "boolean" => "bool",
        "byte" => "i8",
        "short" => "i16",
        "int" => "i32",
        "long" | "integer" | "negativeInteger" | "nonPositiveInteger" => "i64",
        "unsignedByte" => "u8",
        "unsignedShort" => "u16",
        "unsignedInt" => "u32",
        "unsignedLong" | "nonNegativeInteger" | "positiveInteger" => "u64",
        "float" => "f32",
        "double" | "decimal" => "f64",
        "binary" => "Vec<u8>",
        u => panic!("Unknown type: {}", u),
    };
    (rust_type.to_string(), vec![])
}

fn param_rust_type(
    container: &ParamContainer,
    param: &Param,
    config: &Config,
    resource_type_rust_type: impl Fn(&ResourceTypeRef) -> String,
    options_names: &HashMap<Options, String>,
) -> (String, Vec<String>) {
    let (mut param_type, annotations) = if !param.links.is_empty() {
        if let Some(rt) = param.links[0].resource_type.as_ref() {
            let name = resource_type_rust_type(rt);

            if let Some(override_type_name) = config
                .override_type_name
                .as_ref()
                .and_then(|x| x(container, name.as_str(), param, config))
            {
                (override_type_name, vec![])
            } else {
                (name, vec![])
            }
        } else {
            ("url::Url".to_string(), vec![])
        }
    } else if let Some(os) = param.options.as_ref() {
        let options_name = options_names.get(os).unwrap_or_else(|| {
            panic!("Unknown options {:?} for {}", os, param.name);
        });
        (options_name.clone(), vec![])
    } else {
        simple_type_rust_type(container, param, config)
    };

    if param.repeating {
        param_type = format!("Vec<{}>", param_type);
    }

    if config.nillable_in(Some(container), param) {
        param_type = format!("Option<{}>", param_type);
    }

    (param_type, annotations)
}

fn readonly_rust_type(name: &str) -> String {
    if name.starts_with("Option<") && name.ends_with('>') {
        return format!(
            "Option<{}>",
            readonly_rust_type(name[7..name.len() - 1].trim())
        );
    }
    match name {
        "String" => "&str".to_string(),
        x if x.starts_with("Vec<") && x.ends_with('>') => {
            format!("&[{}]", x[4..x.len() - 1].trim())
        }
        x if x.starts_with('*') => x[1..].to_string(),
        x => format!("&{}", x),
    }
}

fn representation_rust_type(r: &RepresentationRef) -> String {
    if let Some(id) = r.id() {
        camel_case_name(id)
    } else {
        "serde_json::Value".to_string()
    }
}

fn escape_rust_reserved(name: &str) -> &str {
    match name {
        "type" => "r#type",
        "match" => "r#match",
        "move" => "r#move",
        "use" => "r#use",
        "loop" => "r#loop",
        "continue" => "r#continue",
        "break" => "r#break",
        "fn" => "r#fn",
        "struct" => "r#struct",
        "enum" => "r#enum",
        "trait" => "r#trait",
        "impl" => "r#impl",
        "pub" => "r#pub",
        "as" => "r#as",
        "const" => "r#const",
        "let" => "r#let",
        name => name,
    }
}

fn generate_representation_struct_json(
    input: &RepresentationDef,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    let name = input.id.as_ref().unwrap().as_str();
    let name = camel_case_name(name);

    let container = ParamContainer::Representation(input);

    for doc in &input.docs {
        lines.extend(generate_doc(doc, 0, config));
    }

    if input.docs.is_empty() {
        lines.push(format!(
            "/// Representation of the `{}` resource\n",
            input.id.as_ref().unwrap()
        ));
    }

    let derive_default = input
        .params
        .iter()
        .all(|x| config.nillable_in(Some(&container), x) || x.default.is_some());

    lines.push(
        "#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]\n".to_string(),
    );

    let visibility = config
        .representation_visibility
        .as_ref()
        .and_then(|x| x(name.as_str()))
        .unwrap_or_else(|| "pub".to_string());

    lines.push(format!(
        "{}struct {} {{\n",
        if visibility.is_empty() {
            "".to_string()
        } else {
            format!("{} ", visibility)
        },
        name
    ));

    for param in &input.params {
        // Check if we should filter this param
        if let Some(filter) = config.filter_param.as_ref() {
            if !filter(param) {
                continue;
            }
        }

        let param_name = snake_case_name(param.name.as_str());

        let param_name = escape_rust_reserved(param_name.as_str());

        let (param_type, annotations) = param_rust_type(
            &container,
            param,
            config,
            |_x| "url::Url".to_string(),
            options_names,
        );

        // We provide accessors for resource types
        let is_pub = true;

        if let Some(r#type) = param.r#type.as_ref() {
            lines.push(format!("    // was: {}\n", r#type));
        }
        if let Some(doc) = param.doc.as_ref() {
            lines.extend(generate_doc(doc, 1, config));
        }

        for ann in annotations {
            lines.push(format!("    {}\n", ann));
        }
        lines.push(format!(
            "    {}{}: {},\n",
            if is_pub { "pub " } else { "" },
            param_name,
            param_type
        ));
        lines.push("\n".to_string());
    }

    lines.push("}\n".to_string());

    if derive_default {
        lines.push("\n".to_owned());
        lines.push(format!("impl Default for {} {{\n", name));
        lines.push("    fn default() -> Self {\n".to_string());
        lines.push("        Self {\n".to_string());
        for param in &input.params {
            // Check if this param was filtered out
            if let Some(filter) = config.filter_param.as_ref() {
                if !filter(param) {
                    continue;
                }
            }

            let param_name = snake_case_name(param.name.as_str());
            let param_name = escape_rust_reserved(param_name.as_str());

            if let Some(default) = param.default.as_ref() {
                if config.nillable_in(Some(&container), param) {
                    lines.push(format!(
                        "            {}: Some({}.parse().expect(\"error parsing default value for {}\")),\n",
                        param_name, quote::quote! {#default}, param.name
                    ));
                } else {
                    lines.push(format!(
                        "            {}: {}.parse().expect(\"error parsing default value for {}\"),\n",
                        param_name, quote::quote! {#default}, param.name
                    ));
                }
            } else {
                lines.push(format!("            {}: Default::default(),\n", param_name));
            }
        }

        lines.push("        }\n".to_string());
        lines.push("    }\n".to_string());
        lines.push("}\n".to_string());
        lines.push("\n".to_string());
    }

    lines.push("\n".to_string());

    lines
}

fn supported_representation_def(d: &RepresentationDef) -> bool {
    // Support text/plain responses with plain-style params
    if let Some(media_type) = &d.media_type {
        if media_type.essence_str() == "text/plain" {
            // Check if it has plain-style params (typical for text/plain responses)
            return d.params.iter().any(|p| p.style == ParamStyle::Plain);
        }
    }
    false
}

/// Generate the Rust type for a representation
///
/// # Arguments
/// * `input` - The representation to generate the Rust type for
/// * `name` - The name of the representation
///
/// # Returns
///
/// The Rust type for the representation
fn rust_type_for_response(
    method: &Method,
    input: &Response,
    name: &str,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> String {
    let container = ParamContainer::Response(method, input);
    let representations = input
        .representations
        .iter()
        .filter(|r| match r {
            Representation::Definition(ref d) => supported_representation_def(d),
            _ => true,
        })
        .collect::<Vec<_>>();
    if representations.len() == 1 {
        // Allow header params for supported representation definitions (like text/plain)
        if let Representation::Definition(d) = representations[0] {
            if !supported_representation_def(d) {
                // Non-supported representations shouldn't have header params
                assert!(input.params.is_empty());
            }
        } else {
            assert!(input.params.is_empty());
        }
        match representations[0] {
            Representation::Reference(ref r) => {
                let id = r.id().unwrap().to_string();
                camel_case_name(id.as_str())
            }
            Representation::Definition(ref d) => {
                // Handle supported representation definitions (like text/plain)
                if supported_representation_def(d) {
                    // Check if there are also header-based return values
                    let mut ret = Vec::new();
                    for param in &input.params {
                        let (param_type, _annotations) = param_rust_type(
                            &container,
                            param,
                            config,
                            resource_type_rust_type,
                            options_names,
                        );
                        ret.push(param_type);
                    }

                    // Add the String body as the first element (for text/plain, etc.)
                    ret.insert(0, "String".to_string());

                    if ret.len() == 1 {
                        ret.into_iter().next().unwrap()
                    } else {
                        format!("({})", ret.join(", "))
                    }
                } else {
                    assert!(d.params.iter().all(|p| p.style == ParamStyle::Header));

                    let mut ret = Vec::new();
                    for param in &input.params {
                        let (param_type, _annotations) = param_rust_type(
                            &container,
                            param,
                            config,
                            resource_type_rust_type,
                            options_names,
                        );
                        ret.push(param_type);
                    }
                    if ret.len() == 1 {
                        ret.into_iter().next().unwrap()
                    } else {
                        format!("({})", ret.join(", "))
                    }
                }
            }
        }
    } else if representations.is_empty() {
        let mut ret = Vec::new();
        for param in &input.params {
            let (param_type, _annotations) = param_rust_type(
                &container,
                param,
                config,
                resource_type_rust_type,
                options_names,
            );
            ret.push(param_type);
        }
        if ret.len() == 1 {
            ret.into_iter().next().unwrap()
        } else {
            format!("({})", ret.join(", "))
        }
    } else {
        todo!(
            "multiple representations for response: {}: {:?}",
            name,
            representations
        );
    }
}

fn format_arg_doc(name: &str, doc: Option<&crate::ast::Doc>, config: &Config) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(doc) = doc.as_ref() {
        let doc = format_doc(doc, config);
        let mut doc_lines = doc
            .trim_start_matches('\n')
            .split('\n')
            .collect::<Vec<_>>()
            .into_iter();
        lines.push(format!(
            "    /// * `{}`: {}\n",
            name,
            doc_lines.next().unwrap().trim_end_matches(' ')
        ));
        for doc_line in doc_lines {
            if doc_line.is_empty() {
                lines.push("    ///\n".to_string());
            } else {
                lines.push(format!("    ///     {}\n", doc_line.trim_end_matches(' ')));
            }
        }
    } else {
        lines.push(format!("    /// * `{}`\n", name));
    }

    lines
}

fn apply_map_fn(map_fn: Option<&str>, ret: &str, nillable: bool) -> String {
    if let Some(map_fn) = map_fn {
        if !nillable {
            if map_fn.starts_with('|') {
                format!("({})({})", map_fn, ret)
            } else {
                format!("{}({})", map_fn, ret)
            }
        } else {
            format!("{}.map({})", ret, map_fn)
        }
    } else {
        ret.to_string()
    }
}

fn serialize_representation_def(
    method: &Method,
    def: &RepresentationDef,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines = vec![];
    fn process_param(
        param: &Param,
        container: &ParamContainer,
        config: &Config,
        cb: impl Fn(&str, &str, &str) -> String,
        options_names: &HashMap<Options, String>,
    ) -> Vec<String> {
        let param_name = escape_rust_reserved(param.name.as_str());

        let (param_type, _annotations) = param_rust_type(
            container,
            param,
            config,
            resource_type_rust_type,
            options_names,
        );
        let param_type = readonly_rust_type(&param_type);
        let mut indent = 4;
        let mut lines = vec![];

        let needs_iter = param_type.starts_with("Vec<") || param_type.starts_with("Option<Vec<");
        let is_optional = param_type.starts_with("Option<");

        if is_optional && param.fixed.is_none() {
            lines.push(format!(
                "{:indent$}if let Some({}) = {} {{\n",
                "",
                param_name,
                param_name,
                indent = indent
            ));
            indent += 4;
        }
        if needs_iter && param.fixed.is_none() {
            lines.push(format!(
                "{:indent$}for {} in {} {{\n",
                "", param_name, param_name
            ));
            indent += 4;
        }

        let value = if let Some(fixed) = param.fixed.as_ref() {
            format!("\"{}\"", fixed)
        } else if param.links.is_empty() {
            format!("&{}.to_string()", param_name)
        } else {
            format!("&{}.url().to_string()", param_name)
        };

        lines.push(format!(
            "{:indent$}{}\n",
            "",
            cb(param_type.as_str(), param.name.as_str(), value.as_str()),
            indent = indent
        ));

        if needs_iter && param.fixed.is_none() {
            indent -= 4;
            lines.push(format!("{:indent$}}}\n", "", indent = indent));
        }

        if is_optional && param.fixed.is_none() {
            indent -= 4;
            lines.push(format!("{:indent$}}}\n", "", indent = indent));
        }

        lines
    }

    let container = ParamContainer::RequestRepresentation(method, def);

    match def.media_type.as_ref().map(|s| s.to_string()).as_deref() {
        Some("multipart/form-data") => {
            let mp_mod = if !config.r#async {
                "reqwest::blocking"
            } else {
                "reqwest"
            };
            lines.push(format!(
                "let mut form = {}::multipart::Form::new();\n",
                mp_mod
            ));
            for param in def.params.iter() {
                lines.extend(process_param(
                    param,
                    &container,
                    config,
                    |param_type, name, value| {
                        format!(
                            "form = form.part(\"{}\", {});",
                            name,
                            if let Some(convert_to_multipart) = config
                                .convert_to_multipart
                                .as_ref()
                                .and_then(|x| x(param_type, value))
                            {
                                convert_to_multipart
                            } else {
                                format!(
                                    "{}::multipart::Part::text({})",
                                    mp_mod,
                                    value.strip_prefix('&').unwrap_or(value)
                                )
                            }
                        )
                    },
                    options_names,
                ));
            }
            lines.push("req = req.multipart(form);\n".to_string());
        }
        Some("application/x-www-form-urlencoded") => {
            lines.push(
                "let mut serializer = form_urlencoded::Serializer::new(String::new());\n"
                    .to_string(),
            );
            for param in def.params.iter() {
                lines.extend(process_param(param, &container, config, |r#type, name, value| {
                    if r#type.contains("[") {
                        format!("for value in {} {{ serializer.append_pair(\"{}\", &value.to_string()); }}", value.strip_prefix("&").unwrap().strip_suffix(".to_string()").unwrap(), name)
                    } else {
                        format!("serializer.append_pair(\"{}\", {});", name, value)
                    }
                }, options_names));
            }
            lines.push("req = req.header(reqwest::header::CONTENT_TYPE, \"application/x-www-form-urlencoded\");\n".to_string());
            lines.push("req = req.body(serializer.finish());\n".to_string());
        }
        Some("application/json") => {
            lines.push("let mut o = serde_json::Value::Object::new();".to_string());

            for param in def.params.iter() {
                lines.extend(process_param(
                    param,
                    &container,
                    config,
                    |_type, name, value| format!("o.insert(\"{}\", {});", name, value),
                    options_names,
                ));
            }

            lines.push("req = req.json(&o);\n".to_string());
        }
        o => {
            panic!("unsupported media type {:?}", o);
        }
    }
    lines
}

/// Generate an expression that converts the `HeaderValue` in `var` to the type of `param`
fn header_value_expr(
    var: &str,
    container: &ParamContainer,
    param: &Param,
    config: &Config,
) -> String {
    if param.repeating {
        panic!("repeating header param {} is not supported", param.name);
    }
    if param.options.is_some() {
        panic!("header param {} with options is not supported", param.name);
    }
    if let Some(link) = param.links.first() {
        return match link.resource_type.as_ref() {
            Some(rt) => format!(
                "{}({}.to_str()?.parse()?)",
                resource_type_rust_type(rt),
                var
            ),
            None => format!("{}.to_str()?.parse::<url::Url>()?", var),
        };
    }
    let (rust_type, _) = simple_type_rust_type(container, param, config);
    format!(
        "{}.to_str()?.parse::<{}>().map_err(|e| wadl::Error::InvalidHeader(\"{}\".to_string(), Box::new(e)))?",
        var, rust_type, param.name
    )
}

/// Generate code for a WADL method (HTTP GET, POST, PUT, DELETE, etc.).
///
/// This function generates Rust methods that correspond to HTTP operations defined
/// in the WADL specification. It creates both representation-based methods and
/// WADL-specific methods when applicable.
///
/// # Arguments
/// * `input` - The WADL method definition containing HTTP method details
/// * `parent_id` - The ID of the parent resource type
/// * `config` - Configuration options for code generation
/// * `options_names` - Mapping of option sets to their generated enum names
///
/// # Returns
/// A vector of strings containing the generated Rust code lines
fn generate_method(
    input: &Method,
    parent_id: &str,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines = generate_method_representation(input, parent_id, config, options_names);

    for response in input.responses.iter() {
        if response.representations.iter().any(|r| {
            r.media_type().as_ref().map(|s| s.to_string()).as_deref() == Some(crate::WADL_MIME_TYPE)
        }) {
            lines.extend(generate_method_wadl(input, parent_id, config))
        }
    }

    lines
}

/// Generate Rust code for a WADL method that retrieves WADL descriptions.
///
/// This function creates methods that fetch WADL representations from endpoints.
/// These methods are generated when a resource supports returning its own WADL
/// description (typically for dynamic API discovery). The generated method will:
/// - Build a request with appropriate WADL accept headers
/// - Parse the returned WADL XML into AST structures
/// - Return the corresponding resource definition
///
/// # Arguments
/// * `input` - The WADL method definition
/// * `parent_id` - The ID of the parent resource type (used for method naming)
/// * `config` - Configuration for code generation (async/sync mode)
///
/// # Returns
/// A vector of strings containing the generated Rust method for WADL retrieval
fn generate_method_wadl(input: &Method, parent_id: &str, config: &Config) -> Vec<String> {
    let mut lines = vec![];

    let name = input.id.as_str();
    let name = name
        .strip_prefix(format!("{}-", parent_id).as_str())
        .unwrap_or(name);
    let name = snake_case_name(name);

    let async_prefix = if config.r#async { "async " } else { "" };

    // Add documentation for WADL method
    lines.push("    /// Retrieve the WADL description for this resource.\n".to_string());
    lines.push("    ///\n".to_string());
    lines.push("    /// This method fetches the WADL (Web Application Description Language) specification\n".to_string());
    lines.push(
        "    /// for the current resource, allowing for runtime API discovery.\n".to_string(),
    );
    lines.push("    ///\n".to_string());
    lines.push("    /// # Returns\n".to_string());
    lines.push("    /// Returns the `wadl::ast::Resource` definition on success, or an error if the request fails.\n".to_string());

    lines.push(format!("    pub {}fn {}_wadl<'a>(&self, client: &'a dyn {}) -> std::result::Result<wadl::ast::Resource, wadl::Error> {{\n", async_prefix, name, config.client_trait_name()));

    lines.push("        let mut url_ = self.url().clone();\n".to_string());
    for param in input
        .request
        .params
        .iter()
        .filter(|p| p.style == ParamStyle::Query)
    {
        if let Some(fixed) = param.fixed.as_ref() {
            assert!(!param.repeating);
            lines.push(format!(
                "        url_.query_pairs_mut().append_pair(\"{}\", \"{}\");\n",
                param.name, fixed
            ));
        }
    }

    lines.push("\n".to_string());

    let method = input.name.as_str();
    if config.r#async {
        lines.push(format!(
            "        let mut req = client.request(reqwest::Method::{}, url_).await;\n",
            method
        ));
    } else {
        lines.push(format!(
            "        let mut req = client.request(reqwest::Method::{}, url_);\n",
            method
        ));
    }

    lines.push(format!(
        "        req = req.header(reqwest::header::ACCEPT, \"{}\");\n",
        crate::WADL_MIME_TYPE
    ));

    lines.push("\n".to_string());

    if config.r#async {
        lines.push("        let wadl: wadl::ast::Application = req.send().await?.error_for_status()?.text().await?.parse()?;\n".to_string());
    } else {
        lines.push("        let wadl: wadl::ast::Application = req.send()?.error_for_status()?.text()?.parse()?;\n".to_string());
    }
    lines.push(
        "        let resource = wadl.get_resource_by_href(self.url()).ok_or(wadl::Error::ResourceNotFound)?;\n".to_string(),
    );

    lines.push("        Ok(resource.clone())\n".to_string());

    lines.push("    }\n".to_string());

    lines.push("\n".to_string());

    lines
}

static DEFAULT_RESPONSE: Response = Response {
    docs: vec![],
    params: vec![],
    status: Some(200),
    representations: vec![],
};

/// Generate Rust code for a WADL method that handles representations.
///
/// This function creates the actual implementation of HTTP methods (GET, POST, PUT, DELETE, etc.)
/// that handle request/response representations. It generates type-safe Rust methods that:
/// - Accept appropriate parameters based on the WADL definition
/// - Build HTTP requests with proper headers and query parameters
/// - Serialize request bodies according to the representation type
/// - Deserialize responses into strongly-typed Rust structures
///
/// # Arguments
/// * `input` - The WADL method definition containing request/response specifications
/// * `parent_id` - The ID of the parent resource type (used for method naming)
/// * `config` - Configuration for code generation (async/sync, visibility, etc.)
/// * `options_names` - Mapping of option sets to their generated enum names
///
/// # Returns
/// A vector of strings containing the generated Rust method implementation
fn generate_method_representation(
    input: &Method,
    parent_id: &str,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines = vec![];

    let name = input.id.as_str();
    let name = name
        .strip_prefix(format!("{}-", parent_id).as_str())
        .unwrap_or(name);
    let name = snake_case_name(name);

    let (ret_type, map_fn) = if input.responses.is_empty() {
        ("()".to_string(), None)
    } else {
        // Find the success response(s) - those with status 2xx or no status specified
        let mut success_responses: Vec<&Response> = input
            .responses
            .iter()
            .filter(|r| r.status.is_none() || (200..300).contains(&r.status.unwrap()))
            .collect();

        if success_responses.is_empty() {
            success_responses.push(&DEFAULT_RESPONSE);
        }

        assert_eq!(
            1,
            success_responses.len(),
            "expected 1 success response for {}, found {}",
            name,
            success_responses.len()
        );

        let mut return_type = rust_type_for_response(
            input,
            success_responses[0],
            input.id.as_str(),
            config,
            options_names,
        );
        let map_fn = if let Some((map_type, map_fn)) = config
            .map_type_for_response
            .as_ref()
            .and_then(|r| r(&name, &return_type, config))
        {
            return_type = map_type;
            Some(map_fn)
        } else {
            None
        };
        (return_type, map_fn)
    };

    let visibility = config
        .method_visibility
        .as_ref()
        .and_then(|x| x(&name, &ret_type))
        .unwrap_or("pub".to_string());

    let mut line = format!(
        "    {}{}fn {}<'a>(&self, client: &'a dyn {}",
        if visibility.is_empty() {
            "".to_string()
        } else {
            format!("{} ", visibility)
        },
        if config.r#async { "async " } else { "" },
        name,
        config.client_trait_name()
    );

    let request_container = ParamContainer::Request(input, &input.request);
    let mut params = input
        .request
        .params
        .iter()
        .map(|p| (p, &request_container))
        .collect::<Vec<_>>();

    let representation_containers = input
        .request
        .representations
        .iter()
        .filter_map(|r| match r {
            Representation::Definition(d) => {
                Some((d, ParamContainer::RequestRepresentation(input, d)))
            }
            Representation::Reference(_) => None,
        })
        .collect::<Vec<_>>();
    params.extend(
        representation_containers
            .iter()
            .flat_map(|(d, container)| d.params.iter().map(move |p| (p, container))),
    );

    // Generate documentation for the method
    if input.docs.is_empty() {
        // Generate a default docstring based on the HTTP method and resource
        let method_verb = match input.name.as_str() {
            "GET" => "Retrieve",
            "POST" => "Create",
            "PUT" => "Update",
            "DELETE" => "Delete",
            "PATCH" => "Partially update",
            "HEAD" => "Get headers for",
            _ => "Perform operation on",
        };
        lines.push(format!("    /// {} the resource.\n", method_verb));
        lines.push("    ///\n".to_string());
    } else {
        for doc in &input.docs {
            lines.extend(generate_doc(doc, 1, config));
        }
    }

    if !params.is_empty() {
        lines.push("    /// # Arguments\n".to_string());
    }

    for representation in &input.request.representations {
        match representation {
            Representation::Definition(_) => {}
            Representation::Reference(r) => {
                let id = camel_case_name(r.id().unwrap());
                line.push_str(format!(", representation: &{}", id).as_str());
            }
        }
    }

    for (param, container) in &params {
        if param.fixed.is_some() {
            continue;
        }
        let (param_type, _annotations) = param_rust_type(
            container,
            param,
            config,
            resource_type_rust_type,
            options_names,
        );
        let param_type = readonly_rust_type(param_type.as_str());
        let param_name = param.name.clone();
        let param_name = escape_rust_reserved(param_name.as_str());

        line.push_str(format!(", {}: {}", param_name, param_type).as_str());

        lines.extend(format_arg_doc(param_name, param.doc.as_ref(), config));
    }

    // Add returns documentation
    if ret_type != "()" {
        lines.push("    ///\n".to_string());
        lines.push("    /// # Returns\n".to_string());
        lines.push(format!(
            "    /// Returns `{}` on success, or an error if the request fails.\n",
            ret_type
        ));
    }

    line.push_str(") -> std::result::Result<");
    line.push_str(ret_type.as_str());

    line.push_str(", wadl::Error> {\n");
    lines.push(line);

    assert!(input
        .request
        .params
        .iter()
        .all(|p| [ParamStyle::Header, ParamStyle::Query].contains(&p.style)));

    lines.push("        let mut url_ = self.url().clone();\n".to_string());
    for param in input
        .request
        .params
        .iter()
        .filter(|p| p.style == ParamStyle::Query)
    {
        if let Some(fixed) = param.fixed.as_ref() {
            assert!(!param.repeating);
            lines.push(format!(
                "        url_.query_pairs_mut().append_pair(\"{}\", \"{}\");\n",
                param.name, fixed
            ));
        } else {
            let param_name = param.name.as_str();
            let param_name = snake_case_name(param_name);
            let param_name = escape_rust_reserved(param_name.as_str());
            let (param_type, _annotations) = param_rust_type(
                &request_container,
                param,
                config,
                resource_type_rust_type,
                options_names,
            );
            let value = if !param.links.is_empty() {
                format!("&{}.url().to_string()", param_name)
            } else {
                format!("&{}.to_string()", param_name)
            };

            let mut indent = 0;

            let needs_iter = param.repeating
                || param_type.starts_with("Vec<")
                || param_type.starts_with("Option<Vec<");

            if param_type.starts_with("Option<") {
                lines.push(format!(
                    "        if let Some({}) = {} {{\n",
                    param_name, param_name
                ));
                indent += 4;
            }
            if needs_iter {
                lines.push(format!(
                    "{:indent$}        for {} in {} {{\n",
                    "", param_name, param_name
                ));
                indent += 4;
            }
            lines.push(format!(
                "{:indent$}        url_.query_pairs_mut().append_pair(\"{}\", {});\n",
                "",
                param.name,
                value,
                indent = indent
            ));
            while indent > 0 {
                lines.push(format!("{:indent$}    }}\n", "", indent = indent));
                indent -= 4;
            }
        }
    }

    lines.push("\n".to_string());

    let method = input.name.as_str();
    if config.r#async {
        lines.push(format!(
            "        let mut req = client.request(reqwest::Method::{}, url_).await;\n",
            method
        ));
    } else {
        lines.push(format!(
            "        let mut req = client.request(reqwest::Method::{}, url_);\n",
            method
        ));
    }

    for representation in &input.request.representations {
        match representation {
            Representation::Definition(ref d) => {
                lines.extend(indent(
                    2,
                    serialize_representation_def(input, d, config, options_names).into_iter(),
                ));
            }
            Representation::Reference(_r) => {
                // TODO(jelmer): Support non-JSON representations
                lines.push("        req = req.json(&representation);\n".to_string());
            }
        };
    }

    let response_mime_types = input
        .responses
        .iter()
        .flat_map(|x| {
            x.representations.iter().filter_map(|x| match x {
                Representation::Definition(ref d) if supported_representation_def(d) => {
                    d.media_type.clone()
                }
                Representation::Reference(_) => {
                    // TODO: Look up media type of reference
                    Some(mime::APPLICATION_JSON)
                }
                _ => None,
            })
        })
        .collect::<Vec<_>>();

    if !response_mime_types.is_empty() {
        lines.push(format!(
            "        req = req.header(reqwest::header::ACCEPT, \"{}\");\n",
            response_mime_types
                .into_iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    for (param, _) in params.iter().filter(|(p, _)| p.style == ParamStyle::Header) {
        let value = if let Some(fixed) = param.fixed.as_ref() {
            format!("\"{}\"", fixed)
        } else {
            let param_name = param.name.as_str();
            let param_name = snake_case_name(param_name);
            let param_name = escape_rust_reserved(param_name.as_str());

            format!("&{}.to_string()", param_name)
        };

        lines.push(format!(
            "        req = req.header(\"{}\", {});\n",
            param.name, value
        ));
    }

    lines.push("\n".to_string());
    if config.r#async {
        lines.push("        let resp = req.send().await?;\n".to_string());
    } else {
        lines.push("        let resp = req.send()?;\n".to_string());
    }

    lines.push("        match resp.status() {\n".to_string());

    let serialize_return_types = |return_types: Vec<(String, bool)>| {
        if return_types.is_empty() {
            "Ok(())".to_string()
        } else if return_types.len() == 1 {
            format!(
                "Ok({})",
                apply_map_fn(map_fn.as_deref(), &return_types[0].0, !return_types[0].1)
            )
        } else {
            let v = format!(
                "({})",
                return_types
                    .iter()
                    .map(|x| x.0.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            format!("Ok({})", apply_map_fn(map_fn.as_deref(), &v, false))
        }
    };

    for response in input.responses.iter() {
        let mut return_types = vec![];

        let container = ParamContainer::Response(input, response);
        for param in response.params.iter() {
            if param.style != ParamStyle::Header {
                panic!(
                    "response param {} in {} has style {:?}; only header params are allowed on responses",
                    param.name, input.id, param.style
                );
            }
            let value = header_value_expr("x", &container, param, config);
            let get = format!("resp.headers().get(\"{}\")", param.name);
            if config.nillable_in(Some(&container), param) {
                return_types.push((
                    format!(
                        "{}.map(|x| -> std::result::Result<_, wadl::Error> {{ Ok({}) }}).transpose()?",
                        get, value
                    ),
                    false,
                ));
            } else {
                return_types.push((
                    format!(
                        "{{ let x = {}.ok_or_else(|| wadl::Error::MissingHeader(\"{}\".to_string()))?; {} }}",
                        get, param.name, value
                    ),
                    true,
                ));
            }
        }

        // TODO(jelmer): match on media type
        if let Some(status) = response.status {
            lines.push(format!("            s if s.as_u16() == {} => {{\n", status));
        } else {
            lines.push("            s if s.is_success() => {\n".to_string());
        }

        if !response.representations.is_empty() {
            lines.push("                let content_type: Option<mime::Mime> = resp.headers().get(reqwest::header::CONTENT_TYPE).map(|x| -> std::result::Result<_, wadl::Error> { Ok(x.to_str()?.parse()?) }).transpose()?;\n".to_string());
            lines.push(
                "                match content_type.as_ref().map(|x| x.essence_str()) {\n"
                    .to_string(),
            );
            for representation in response.representations.iter() {
                let media_type = representation
                    .media_type()
                    .unwrap_or(&mime::APPLICATION_JSON);
                lines.push(format!(
                    "                    Some(\"{}\") => {{\n",
                    media_type
                ));
                let t = match representation {
                    Representation::Definition(d) => {
                        // Handle text/plain responses
                        if let Some(media_type) = &d.media_type {
                            if media_type.essence_str() == "text/plain"
                                && d.params.iter().any(|p| p.style == ParamStyle::Plain)
                            {
                                Some((
                                    format!(
                                        "resp.text(){}?",
                                        if config.r#async { ".await" } else { "" }
                                    ),
                                    true,
                                ))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    }
                    Representation::Reference(r) => {
                        let rt = representation_rust_type(r);

                        Some((
                            format!(
                                "resp.json::<{}>(){}?",
                                rt,
                                if config.r#async { ".await" } else { "" }
                            ),
                            true,
                        ))
                    }
                };
                if let Some(t) = t {
                    // Reading the body consumes the response, so read the headers first.
                    let mut return_types = return_types
                        .iter()
                        .enumerate()
                        .map(|(i, (value, nillable))| {
                            lines.push(format!(
                                "                        let header_{} = {};\n",
                                i, value
                            ));
                            (format!("header_{}", i), *nillable)
                        })
                        .collect::<Vec<_>>();
                    return_types.insert(0, t);
                    lines.push(format!(
                        "                             {}\n",
                        serialize_return_types(return_types)
                    ));
                } else {
                    lines.push("                        unimplemented!();\n".to_string());
                }
                lines.push("                        }\n".to_string());
            }
            lines.push(
                "                    _ => { Err(wadl::Error::UnhandledContentType(content_type)) }\n"
                    .to_string(),
            );
            lines.push("                }\n".to_string());
        } else {
            lines.push(format!(
                "                {}\n",
                serialize_return_types(return_types)
            ));
        }

        lines.push("            }\n".to_string());
    }
    if input.responses.is_empty() {
        lines.push("            s if s.is_success() => Ok(()),\n".to_string());
    }
    lines.push("            s => Err(wadl::Error::UnhandledStatus(s))\n".to_string());
    lines.push("        }\n".to_string());
    lines.push("    }\n".to_string());
    lines.push("\n".to_string());

    if let Some(extend_method) = config.extend_method.as_ref() {
        lines.extend(extend_method(parent_id, &name, &ret_type, config));
    }

    lines
}

fn generate_resource_type(
    input: &ResourceType,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines = vec![];

    for doc in &input.docs {
        lines.extend(generate_doc(doc, 0, config));
    }

    let name = input.id.as_str();
    let name = camel_case_name(name);

    let visibility = config
        .resource_type_visibility
        .as_ref()
        .and_then(|x| x(name.as_str()))
        .unwrap_or("pub".to_string());

    lines.push(format!(
        "{}struct {} (reqwest::Url);\n",
        if visibility.is_empty() {
            "".to_string()
        } else {
            format!("{} ", visibility)
        },
        name
    ));

    lines.push("\n".to_string());

    lines.push(format!("impl {} {{\n", name));

    for method in &input.methods {
        // Check if we should filter this method
        if let Some(filter) = config.filter_method.as_ref() {
            if !filter(method) {
                continue;
            }
        }

        lines.extend(generate_method(
            method,
            input.id.as_str(),
            config,
            options_names,
        ));
    }

    lines.push("}\n".to_string());
    lines.push("\n".to_string());
    lines.push(format!("impl wadl::Resource for {} {{\n", name));
    lines.push("    fn url(&self) -> &reqwest::Url {\n".to_string());
    lines.push("        &self.0\n".to_string());
    lines.push("    }\n".to_string());
    lines.push("}\n".to_string());
    lines.push("\n".to_string());
    lines
}

fn generate_resource(
    input: &Resource,
    base_url: Option<&Url>,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines = vec![];

    // Derive a name from the resource's id or path
    let base_name = if let Some(id) = &input.id {
        camel_case_name(id.as_str())
    } else if let Some(path) = &input.path {
        // Convert path to a valid Rust identifier
        let path = path.trim_start_matches('/');
        let path = path.trim_end_matches('/');
        let name = camel_case_name(path);
        if name.is_empty() {
            return lines; // Skip resources with empty path (just type references)
        }
        name
    } else {
        return lines; // Skip resources without id or path
    };
    let parent_id = input.id.as_deref().unwrap_or(&base_name);
    // The suffix keeps resource structs apart from resource type, representation and
    // options types derived from the same name.
    let name = format!("{}Resource", base_name);

    for doc in &input.docs {
        lines.extend(generate_doc(doc, 0, config));
    }

    let visibility = config
        .resource_type_visibility
        .as_ref()
        .and_then(|x| x(name.as_str()))
        .unwrap_or("pub".to_string());

    lines.push(format!(
        "{}struct {} (reqwest::Url);\n",
        if visibility.is_empty() {
            "".to_string()
        } else {
            format!("{} ", visibility)
        },
        name
    ));

    lines.push("\n".to_string());

    lines.push(format!("impl {} {{\n", name));

    // Generate constructor
    if let Some(resource_url) = input.url(base_url) {
        lines.push(format!(
            "    pub fn new() -> Self {{\n        Self(reqwest::Url::parse(\"{}\").expect(\"Valid URL from WADL\"))\n    }}\n",
            resource_url
        ));
        lines.push("\n".to_string());

        for method in &input.methods {
            // Check if we should filter this method
            if let Some(filter) = config.filter_method.as_ref() {
                if !filter(method) {
                    continue;
                }
            }

            lines.extend(generate_method(method, parent_id, config, options_names));
        }

        lines.push("}\n".to_string());
        lines.push("\n".to_string());
        lines.push(format!("impl wadl::Resource for {} {{\n", name));
        lines.push("    fn url(&self) -> &reqwest::Url {\n".to_string());
        lines.push("        &self.0\n".to_string());
        lines.push("    }\n".to_string());
        lines.push("}\n".to_string());
        lines.push("\n".to_string());

        // Generate code for subresources recursively
        for subresource in &input.subresources {
            lines.extend(generate_resource(
                subresource,
                Some(&resource_url),
                config,
                options_names,
            ));
        }
    }

    lines
}

fn generate_resources(
    resources: &Resources,
    config: &Config,
    options_names: &HashMap<Options, String>,
) -> Vec<String> {
    let mut lines = vec![];

    for resource in &resources.resources {
        lines.extend(generate_resource(
            resource,
            resources.base.as_ref(),
            config,
            options_names,
        ));
    }

    lines
}

#[derive(Default)]
#[allow(clippy::type_complexity)]
/// Configuration for code generation
pub struct Config {
    /// Whether to generate async code
    pub r#async: bool,

    /// Map XML namespace URIs to Rust module paths
    ///
    /// A param whose type is in one of these namespaces gets the type with the same name in
    /// the module, e.g. `crate::types::Foo` for `type="t:Foo"` if the `t` prefix is bound
    /// to a namespace that maps to `crate::types`. These take precedence over
    /// `override_type_name`.
    pub type_namespaces: HashMap<String, String>,

    /// Override the rust type of a parameter
    ///
    /// Called with the container, the type name the parameter would otherwise get and the
    /// parameter itself. The type name is `xsd:<name>` for XML Schema types,
    /// `{namespace}name` for other namespaced types, `string` for params without a declared
    /// type and the resource type name for links.
    pub override_type_name:
        Option<Box<dyn Fn(&ParamContainer, &str, &Param, &Config) -> Option<String>>>,

    /// Support renaming param accessor functions
    pub param_accessor_rename: Option<Box<dyn Fn(&str, &str) -> Option<String>>>,

    /// Whether to strip code examples from the docstrings
    ///
    /// This is useful if the code examples are not valid rust code.
    pub strip_code_examples: bool,

    /// Generate custom trait implementations for representations
    pub generate_representation_traits: Option<
        Box<dyn Fn(&RepresentationDef, &str, &RepresentationDef, &Config) -> Option<Vec<String>>>,
    >,

    /// Return the visibility of a representation
    pub representation_visibility: Option<Box<dyn Fn(&str) -> Option<String>>>,

    /// Return the visibility of a representation accessor
    pub accessor_visibility: Option<Box<dyn Fn(&str, &str) -> Option<String>>>,

    /// Return the visibility of a resource type
    pub resource_type_visibility: Option<Box<dyn Fn(&str) -> Option<String>>>,

    /// Map a method response type to a different type and a function to map the response
    pub map_type_for_response: Option<Box<dyn Fn(&str, &str, &Config) -> Option<(String, String)>>>,

    /// Map an accessor function name to a different type
    pub map_type_for_accessor: Option<Box<dyn Fn(&str) -> Option<(String, String)>>>,

    /// Extend the generated accessor
    pub extend_accessor: Option<Box<dyn Fn(&Param, &'_ str, &'_ str, &Config) -> Vec<String>>>,

    /// Extend the generated method
    pub extend_method: Option<Box<dyn Fn(&str, &str, &str, &Config) -> Vec<String>>>,

    /// Retrieve visibility for a method
    pub method_visibility: Option<Box<dyn Fn(&str, &str) -> Option<String>>>,

    /// Return whether a param is deprecated
    pub deprecated_param: Option<Box<dyn Fn(&Param) -> bool>>,

    /// Return the name for an enum representation a set of options
    ///
    /// The callback can be used to determine if the name is already taken.
    pub options_enum_name: Option<Box<dyn Fn(&Param, Box<dyn Fn(&str) -> bool>) -> String>>,

    /// Reformat a docstring; should already be in markdown
    pub reformat_docstring: Option<Box<dyn Fn(&str) -> String>>,

    /// Convert a string to a multipart Part, given a type name and value
    pub convert_to_multipart: Option<Box<dyn Fn(&str, &str) -> Option<String>>>,

    /// Check whether a parameter can be nil.
    ///
    /// The container, when known, lets callers vary the decision by context
    /// (e.g. treat all representation/response fields as nullable).
    pub nillable_param: Option<Box<dyn Fn(Option<&ParamContainer>, &Param) -> bool>>,

    /// Filter resource types and representations by ID
    /// Return true to include the resource type/representation
    pub filter_by_id: Option<Box<dyn Fn(&str) -> bool>>,

    /// Filter representation params/fields
    /// Return true to include the field/accessor
    /// This is used to filter out fields that reference filtered-out types
    pub filter_param: Option<Box<dyn Fn(&Param) -> bool>>,

    /// Filter methods
    /// Return true to include the method
    /// This is used to filter out methods that reference filtered-out types in parameters
    pub filter_method: Option<Box<dyn Fn(&Method) -> bool>>,
}

impl Config {
    /// Return identifier of the wadl client
    pub fn client_trait_name(&self) -> &'static str {
        if self.r#async {
            "wadl::r#async::Client"
        } else {
            "wadl::blocking::Client"
        }
    }

    /// Check whether the parameter can be nil.
    pub fn nillable(&self, param: &Param) -> bool {
        self.nillable_in(None, param)
    }

    /// Check whether the parameter can be nil, given its container.
    pub fn nillable_in(&self, container: Option<&ParamContainer>, param: &Param) -> bool {
        if let Some(nillable_param) = self.nillable_param.as_ref() {
            nillable_param(container, param)
        } else {
            !param.required
        }
    }
}

fn enum_rust_value(option: &str) -> String {
    let name = camel_case_name(option.replace(' ', "-").as_str());

    // Now, strip all characters not allowed in rust identifiers
    let name = name
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect::<String>();

    // If the identifier starts with a digit, prefix it with '_' to make it a valid identifier
    if name.chars().next().unwrap().is_numeric() {
        format!("_{}", name)
    } else {
        name
    }
}

fn generate_options(name: &str, options: &crate::ast::Options) -> Vec<String> {
    let mut lines = vec![];

    lines.push("#[derive(Debug, Clone, Copy, PartialEq, Eq, std::hash::Hash, serde::Serialize, serde::Deserialize)]\n".to_string());
    lines.push(format!("pub enum {} {{\n", name));

    let mut option_map = HashMap::new();

    for option in options.keys() {
        let rust_name = enum_rust_value(option);
        lines.push(format!("    #[serde(rename = \"{}\")]\n", option));
        lines.push(format!("    {},\n", rust_name));
        option_map.insert(option, rust_name);
    }
    lines.push("}\n".to_string());
    lines.push("\n".to_string());

    lines.push(format!("impl std::fmt::Display for {} {{\n", name));
    lines.push(
        "    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n".to_string(),
    );
    lines.push("        match self {\n".to_string());
    for (option, rust_name) in option_map {
        lines.push(format!(
            "            {}::{} => write!(f, \"{}\"),\n",
            name, rust_name, option
        ));
    }
    lines.push("        }\n".to_string());
    lines.push("    }\n".to_string());
    lines.push("}\n".to_string());
    lines
}

fn options_rust_enum_name(param: &Param, options: &HashMap<Options, String>) -> String {
    let mut name = camel_case_name(param.name.as_str());
    while options.values().any(|v| v == &name) {
        name = format!("{}_", name);
    }
    name
}

/// Generate code from a WADL application definition.
///
/// This function generates Rust code from a WADL application definition.
/// The generated code includes Rust types for the representations and
/// resource types defined in the WADL application, as well as methods
/// for interacting with the resources.
///
/// # Arguments
/// * `app` - The WADL application definition.
/// * `config` - Configuration for the code generation.
pub fn generate(app: &Application, config: &Config) -> String {
    let mut lines = vec![];

    let mut options = HashMap::new();

    for param in app.iter_all_params() {
        if let Some(os) = &param.options {
            if options.contains_key(os) {
                continue;
            }
            let name = if let Some(enum_name_fn) = config.options_enum_name.as_ref() {
                let cb_options = options.clone();
                let name = enum_name_fn(
                    param,
                    Box::new(move |name: &str| -> bool { cb_options.values().any(|v| v == name) }),
                );
                let taken = options
                    .iter()
                    .filter_map(|(k, v)| if v == &name { Some(k) } else { None })
                    .collect::<Vec<_>>();
                if !taken.is_empty() {
                    panic!(
                        "Enum name {} is already taken by {:?} ({:?})",
                        name, taken, options
                    );
                }
                name
            } else {
                options_rust_enum_name(param, &options)
            };
            let enum_lines = generate_options(name.as_str(), os);
            options.insert(os.clone(), name);
            lines.extend(enum_lines);
        }
    }

    for doc in &app.docs {
        lines.extend(generate_doc(doc, 0, config));
    }

    for representation in &app.representations {
        if let Some(filter) = config.filter_by_id.as_ref() {
            if let Some(id) = representation.id.as_ref() {
                if !filter(id) {
                    continue;
                }
            }
        }
        lines.extend(generate_representation(representation, config, &options));
    }

    for resource_type in &app.resource_types {
        if let Some(filter) = config.filter_by_id.as_ref() {
            if !filter(&resource_type.id) {
                continue;
            }
        }
        lines.extend(generate_resource_type(resource_type, config, &options));
    }

    for resources in &app.resources {
        lines.extend(generate_resources(resources, config, &options));
    }

    lines.concat()
}

fn indent(indent: usize, lines: impl Iterator<Item = String>) -> impl Iterator<Item = String> {
    lines.map(move |line| format!("{}{}", " ".repeat(indent * 4), line))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_camel_case_name() {
        assert_eq!(camel_case_name("foo-bar"), "FooBar");
        assert_eq!(camel_case_name("foo-bar-baz"), "FooBarBaz");
        assert_eq!(camel_case_name("foo-bar-baz-quux"), "FooBarBazQuux");
        assert_eq!(camel_case_name("_foo-bar"), "_fooBar");
        assert_eq!(camel_case_name("service-root-json"), "ServiceRootJson");
        assert_eq!(camel_case_name("get-some-URL"), "GetSomeURL");
    }

    #[test]
    fn test_generate_empty() {
        let input = crate::ast::Application {
            docs: vec![],
            representations: vec![],
            resource_types: vec![],
            resources: vec![],
            grammars: vec![],
        };
        let config = Config::default();
        let lines = generate(&input, &config);
        assert_eq!(lines, "".to_string());
    }

    #[test]
    fn test_enum_rust_value() {
        assert_eq!(enum_rust_value("foo"), "Foo");
        assert_eq!(enum_rust_value("foo bar"), "FooBar");
        assert_eq!(enum_rust_value("foo bar blah"), "FooBarBlah");
        assert_eq!(enum_rust_value("foo-bar"), "FooBar");
    }

    #[test]
    fn test_snake_case_name() {
        assert_eq!(snake_case_name("F"), "f");
        assert_eq!(snake_case_name("FooBar"), "foo_bar");
        assert_eq!(snake_case_name("FooBarBaz"), "foo_bar_baz");
        assert_eq!(snake_case_name("FooBarBazQuux"), "foo_bar_baz_quux");
        assert_eq!(snake_case_name("_FooBar"), "_foo_bar");
        assert_eq!(snake_case_name("ServiceRootJson"), "service_root_json");
        assert_eq!(snake_case_name("GetSomeURL"), "get_some_url");
    }

    #[test]
    fn test_strip_code_examples() {
        let input = r#"This is a test
```python
def foo():
    pass
```

This is another test
```python
def bar():
    pass
```
"#;
        let expected = r#"This is a test

This is another test"#;
        assert_eq!(strip_code_examples(input.to_string()), expected);
    }

    #[test]
    fn test_format_doc_plain() {
        let doc = Doc {
            title: None,
            lang: None,
            content: "This is a test".to_string(),
            xmlns: None,
        };

        assert_eq!(
            format_doc(&doc, &Config::default()),
            "This is a test".to_string()
        );
    }

    #[test]
    fn test_format_doc_html() {
        let doc = Doc {
            title: None,
            lang: None,
            content: "<p>This is a test</p>".to_string(),
            xmlns: Some("http://www.w3.org/1999/xhtml".parse().unwrap()),
        };

        assert_eq!(
            format_doc(&doc, &Config::default()),
            "This is a test".to_string()
        );
    }

    #[test]
    fn test_format_doc_html_link() {
        let doc = Doc {
            title: None,
            lang: None,
            content: "<p>This is a <a href=\"https://example.com\">test</a></p>".to_string(),
            xmlns: Some("http://www.w3.org/1999/xhtml".parse().unwrap()),
        };

        assert_eq!(
            format_doc(&doc, &Config::default()),
            "This is a [test](https://example.com)".to_string()
        );
    }

    #[test]
    fn test_generate_doc_plain() {
        let doc = Doc {
            title: Some("Foo".to_string()),
            lang: None,
            content: "This is a test".to_string(),
            xmlns: None,
        };

        assert_eq!(
            generate_doc(&doc, 0, &Config::default()),
            vec![
                "/// # Foo\n".to_string(),
                "///\n".to_string(),
                "/// This is a test\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_generate_doc_html() {
        let doc = Doc {
            title: Some("Foo".to_string()),
            lang: None,
            content: "<p>This is a test</p>".to_string(),
            xmlns: Some("http://www.w3.org/1999/xhtml".parse().unwrap()),
        };

        assert_eq!(
            generate_doc(&doc, 0, &Config::default()),
            vec![
                "/// # Foo\n".to_string(),
                "///\n".to_string(),
                "/// This is a test\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_generate_doc_multiple_lines() {
        let doc = Doc {
            title: Some("Foo".to_string()),
            lang: None,
            content: "This is a test\n\nThis is another test".to_string(),
            xmlns: None,
        };

        assert_eq!(
            generate_doc(&doc, 0, &Config::default()),
            vec![
                "/// # Foo\n".to_string(),
                "///\n".to_string(),
                "/// This is a test\n".to_string(),
                "///\n".to_string(),
                "/// This is another test\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_resource_type_rust_type() {
        use std::str::FromStr;
        let rt = ResourceTypeRef::from_str("https://api.launchpad.net/1.0/#person").unwrap();
        assert_eq!(resource_type_rust_type(&rt), "Person");
    }

    #[test]
    fn test_simple_type_rust_type_xsd() {
        let mut param = Param {
            name: "p".to_string(),
            r#type: None,
            required: true,
            repeating: false,
            fixed: None,
            doc: None,
            options: None,
            default: None,
            id: None,
            style: ParamStyle::Plain,
            path: None,
            links: vec![],
        };
        let rd = RepresentationDef::default();
        let container = ParamContainer::Representation(&rd);
        let mut got = vec![];
        for t in [
            "time",
            "anyURI",
            "token",
            "long",
            "integer",
            "unsignedInt",
            "nonNegativeInteger",
            "double",
            "decimal",
            "float",
        ] {
            param.r#type = Some(TypeName::xsd(t));
            got.push(simple_type_rust_type(&container, &param, &Config::default()).0);
        }
        assert_eq!(
            got,
            vec![
                "chrono::NaiveTime",
                "url::Url",
                "String",
                "i64",
                "i64",
                "u32",
                "u64",
                "f64",
                "f64",
                "f32",
            ]
        );
    }

    #[test]
    fn test_simple_type_rust_type_namespaces() {
        let mut param = Param {
            name: "p".to_string(),
            r#type: Some(TypeName {
                namespace: Some("urn:example:types".to_string()),
                name: "Wrapper<i32>".to_string(),
            }),
            required: true,
            repeating: false,
            fixed: None,
            doc: None,
            options: None,
            default: None,
            id: None,
            style: ParamStyle::Plain,
            path: None,
            links: vec![],
        };
        let rd = RepresentationDef::default();
        let container = ParamContainer::Representation(&rd);
        let config = Config {
            type_namespaces: maplit::hashmap! {
                "urn:example:types".to_string() => "crate::types".to_string(),
            },
            override_type_name: Some(Box::new(|_, type_name, _, _| {
                Some(format!("Overridden<{}>", type_name))
            })),
            ..Default::default()
        };
        let resolve = |param: &Param| simple_type_rust_type(&container, param, &config).0;

        // Mapped namespaces take precedence over override_type_name.
        assert_eq!(resolve(&param), "crate::types::Wrapper<i32>");

        param.r#type = Some(TypeName::xsd("int"));
        assert_eq!(resolve(&param), "Overridden<xsd:int>");

        param.r#type = None;
        assert_eq!(resolve(&param), "Overridden<string>");
    }

    #[test]
    #[should_panic(expected = "Unknown type {urn:other}Foo for param p")]
    fn test_simple_type_rust_type_unmapped_namespace() {
        let param = Param {
            name: "p".to_string(),
            r#type: Some(TypeName {
                namespace: Some("urn:other".to_string()),
                name: "Foo".to_string(),
            }),
            required: true,
            repeating: false,
            fixed: None,
            doc: None,
            options: None,
            default: None,
            id: None,
            style: ParamStyle::Plain,
            path: None,
            links: vec![],
        };
        let rd = RepresentationDef::default();
        simple_type_rust_type(
            &ParamContainer::Representation(&rd),
            &param,
            &Config::default(),
        );
    }

    #[test]
    fn test_param_rust_type() {
        use std::str::FromStr;
        let rt = ResourceTypeRef::from_str("https://api.launchpad.net/1.0/#person").unwrap();
        let mut param = Param {
            name: "person".to_string(),
            r#type: None,
            required: true,
            repeating: false,
            fixed: None,
            doc: None,
            options: None,
            default: None,
            id: None,
            style: ParamStyle::Plain,
            path: None,
            links: vec![crate::ast::Link {
                resource_type: Some(rt),
                relation: None,
                reverse_relation: None,
                doc: None,
            }],
        };

        let method = Method {
            docs: vec![],
            id: "getPerson".to_string(),
            name: "getPerson".to_string(),
            request: Request {
                docs: vec![],
                params: vec![param.clone()],
                representations: vec![],
            },
            responses: vec![Response {
                status: None,
                docs: vec![],
                params: vec![param.clone()],
                representations: vec![],
            }],
        };

        let container = ParamContainer::Request(&method, &method.request);

        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "Person");

        param.required = false;
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "Option<Person>");

        param.repeating = true;
        param.required = true;
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "Vec<Person>");

        param.repeating = false;
        param.r#type = None;
        param.links = vec![];
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "String");

        param.r#type = Some(TypeName {
            namespace: None,
            name: "binary".to_string(),
        });
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "Vec<u8>");

        param.r#type = Some(TypeName::xsd("date"));
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "chrono::NaiveDate");

        // A fully-qualified Rust path is passed through verbatim.
        param.r#type = Some(TypeName {
            namespace: None,
            name: "some_crate::types::Custom<bool>".to_string(),
        });
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "some_crate::types::Custom<bool>");

        param.r#type = None;
        param.options = Some(Options::from(vec!["one".to_string(), "two".to_string()]));
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &Config::default(),
            resource_type_rust_type,
            &maplit::hashmap! {
                Options::from(vec!["one".to_string(), "two".to_string()]) => "MyOptions".to_string(),
            },
        );
        assert_eq!(param_type, "MyOptions");
    }

    #[test]
    fn test_override_type_name_sees_param() {
        let param = Param {
            name: "data".to_string(),
            r#type: None,
            required: true,
            repeating: false,
            fixed: None,
            doc: None,
            options: None,
            default: None,
            id: None,
            style: ParamStyle::Plain,
            path: Some("$['data']".to_string()),
            links: vec![],
        };
        let rd = RepresentationDef {
            id: Some("thing".to_string()),
            ..Default::default()
        };
        let container = ParamContainer::Representation(&rd);
        let config = Config {
            override_type_name: Some(Box::new(|_, type_name, param, _| {
                assert_eq!(type_name, "string");
                (param.path.as_deref() == Some("$['data']")).then(|| "Vec<u8>".to_string())
            })),
            ..Default::default()
        };
        let (param_type, _) = param_rust_type(
            &container,
            &param,
            &config,
            resource_type_rust_type,
            &HashMap::new(),
        );
        assert_eq!(param_type, "Vec<u8>");
    }

    #[test]
    fn test_nillable_param_container() {
        // A nillable_param callback can use the container to vary the
        // decision: here, treat every representation field as nullable
        // regardless of its `required` flag, while leaving others alone.
        let config = Config {
            nillable_param: Some(Box::new(|container, param| {
                matches!(container, Some(ParamContainer::Representation(_))) || !param.required
            })),
            ..Default::default()
        };

        let param = Param {
            name: "description".to_string(),
            r#type: None,
            required: true,
            repeating: false,
            fixed: None,
            doc: None,
            options: None,
            default: None,
            id: None,
            style: ParamStyle::Plain,
            path: None,
            links: vec![],
        };

        let rep = RepresentationDef {
            media_type: None,
            element: None,
            profile: None,
            docs: vec![],
            id: Some("project-full".to_string()),
            params: vec![param.clone()],
        };

        // Required, but inside a representation -> nullable.
        assert!(config.nillable_in(Some(&ParamContainer::Representation(&rep)), &param));
        // Required, no container -> falls back to !required (not nullable).
        assert!(!config.nillable(&param));
    }

    #[test]
    fn test_readonly_rust_type() {
        assert_eq!(readonly_rust_type("String"), "&str");
        assert_eq!(readonly_rust_type("Vec<String>"), "&[String]");
        assert_eq!(
            readonly_rust_type("Option<Vec<String>>"),
            "Option<&[String]>"
        );
        assert_eq!(readonly_rust_type("Option<String>"), "Option<&str>");
        assert_eq!(readonly_rust_type("usize"), "&usize");
    }

    #[test]
    fn test_escape_rust_reserved() {
        assert_eq!(escape_rust_reserved("type"), "r#type");
        assert_eq!(escape_rust_reserved("match"), "r#match");
        assert_eq!(escape_rust_reserved("move"), "r#move");
        assert_eq!(escape_rust_reserved("use"), "r#use");
        assert_eq!(escape_rust_reserved("loop"), "r#loop");
        assert_eq!(escape_rust_reserved("continue"), "r#continue");
        assert_eq!(escape_rust_reserved("break"), "r#break");
        assert_eq!(escape_rust_reserved("fn"), "r#fn");
        assert_eq!(escape_rust_reserved("struct"), "r#struct");
        assert_eq!(escape_rust_reserved("enum"), "r#enum");
        assert_eq!(escape_rust_reserved("trait"), "r#trait");
        assert_eq!(escape_rust_reserved("impl"), "r#impl");
        assert_eq!(escape_rust_reserved("pub"), "r#pub");
        assert_eq!(escape_rust_reserved("as"), "r#as");
        assert_eq!(escape_rust_reserved("const"), "r#const");
        assert_eq!(escape_rust_reserved("let"), "r#let");
        assert_eq!(escape_rust_reserved("foo"), "foo");
    }

    #[test]
    fn test_representation_rust_type() {
        let rt = RepresentationRef::Id("person".to_string());
        assert_eq!(representation_rust_type(&rt), "Person");
    }

    #[test]
    fn test_generate_representation() {
        let input = RepresentationDef {
            media_type: Some("application/json".parse().unwrap()),
            element: None,
            profile: None,
            docs: vec![],
            id: Some("person".to_string()),
            params: vec![
                Param {
                    name: "name".to_string(),
                    r#type: None,
                    style: ParamStyle::Plain,
                    required: true,
                    doc: Some(Doc::new("The name of the person".to_string())),
                    path: None,
                    id: None,
                    repeating: false,
                    fixed: None,
                    links: vec![],
                    options: None,
                    default: None,
                },
                Param {
                    name: "age".to_string(),
                    r#type: Some(TypeName::xsd("int")),
                    required: true,
                    doc: Some(Doc::new("The age of the person".to_string())),
                    style: ParamStyle::Query,
                    path: None,
                    id: None,
                    repeating: false,
                    fixed: None,
                    links: vec![],
                    options: None,
                    default: None,
                },
            ],
        };

        let config = Config::default();

        let lines = generate_representation_struct_json(&input, &config, &HashMap::new());

        assert_eq!(
            lines,
            vec![
                "/// Representation of the `person` resource\n".to_string(),
                "#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]\n"
                    .to_string(),
                "pub struct Person {\n".to_string(),
                "    /// The name of the person\n".to_string(),
                "    pub name: String,\n".to_string(),
                "\n".to_string(),
                "    // was: xsd:int\n".to_string(),
                "    /// The age of the person\n".to_string(),
                "    pub age: i32,\n".to_string(),
                "\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_supported_representation_def() {
        let mut d = RepresentationDef {
            media_type: Some(crate::WADL_MIME_TYPE.parse().unwrap()),
            ..Default::default()
        };
        assert!(!supported_representation_def(&d));

        d.media_type = Some(XHTML_MIME_TYPE.parse().unwrap());
        assert!(!supported_representation_def(&d));

        d.media_type = Some("application/json".parse().unwrap());
        assert!(!supported_representation_def(&d));

        // text/plain without plain params should not be supported
        d.media_type = Some("text/plain".parse().unwrap());
        d.params = vec![];
        assert!(!supported_representation_def(&d));

        // text/plain with plain params should be supported
        d.params = vec![Param {
            name: "return".to_string(),
            r#type: None,
            style: ParamStyle::Plain,
            required: false,
            repeating: false,
            fixed: None,
            doc: None,
            path: None,
            id: None,
            links: vec![],
            options: None,
            default: None,
        }];
        assert!(supported_representation_def(&d));
    }

    #[test]
    fn test_rust_type_for_response() {
        let mut input = Response {
            params: vec![Param {
                id: Some("foo".to_string()),
                name: "foo".to_string(),
                r#type: None,
                style: ParamStyle::Header,
                doc: None,
                required: true,
                repeating: false,
                fixed: None,
                path: None,
                links: Vec::new(),
                options: None,
                default: None,
            }],
            ..Default::default()
        };

        let method = Method {
            name: "GET".to_string(),
            id: "get".to_string(),
            docs: Vec::new(),
            request: Request::default(),
            responses: vec![input.clone()],
        };

        assert_eq!(
            rust_type_for_response(&method, &input, "foo", &Config::default(), &HashMap::new()),
            "String".to_string()
        );

        input.params = vec![
            Param {
                id: Some("foo".to_string()),
                name: "foo".to_string(),
                r#type: None,
                style: ParamStyle::Header,
                doc: None,
                required: true,
                repeating: false,
                fixed: None,
                path: None,
                links: Vec::new(),
                options: None,
                default: None,
            },
            Param {
                id: Some("bar".to_string()),
                name: "bar".to_string(),
                r#type: None,
                style: ParamStyle::Header,
                doc: None,
                required: true,
                repeating: false,
                fixed: None,
                path: None,
                links: Vec::new(),
                options: None,
                default: None,
            },
        ];
        assert_eq!(
            rust_type_for_response(&method, &input, "foo", &Config::default(), &HashMap::new()),
            "(String, String)".to_string()
        );

        input.params = vec![Param {
            id: Some("foo".to_string()),
            name: "foo".to_string(),
            r#type: None,
            style: ParamStyle::Header,
            doc: None,
            required: true,
            repeating: false,
            fixed: None,
            path: None,
            links: vec![Link {
                relation: None,
                reverse_relation: None,
                resource_type: Some("http://example.com/#foo".parse().unwrap()),
                doc: None,
            }],
            options: None,
            default: None,
        }];
        assert_eq!(
            rust_type_for_response(&method, &input, "foo", &Config::default(), &HashMap::new()),
            "Foo".to_string()
        );

        input.params = vec![Param {
            id: Some("foo".to_string()),
            name: "foo".to_string(),
            r#type: None,
            style: ParamStyle::Header,
            doc: None,
            required: true,
            repeating: false,
            fixed: None,
            path: None,
            links: vec![Link {
                relation: None,
                reverse_relation: None,
                resource_type: Some("http://example.com/#foo".parse().unwrap()),
                doc: None,
            }],
            options: None,
            default: None,
        }];
        assert_eq!(
            rust_type_for_response(&method, &input, "foo", &Config::default(), &HashMap::new()),
            "Foo".to_string()
        );

        input.params = vec![Param {
            id: None,
            name: "foo".to_string(),
            r#type: None,
            style: ParamStyle::Header,
            doc: None,
            required: true,
            repeating: false,
            fixed: None,
            options: None,
            default: None,
            path: None,
            links: vec![Link {
                relation: None,
                reverse_relation: None,
                resource_type: None,
                doc: None,
            }],
        }];
        assert_eq!(
            rust_type_for_response(&method, &input, "foo", &Config::default(), &HashMap::new()),
            "url::Url".to_string()
        );
    }

    #[test]
    fn test_format_arg_doc() {
        let config = Config::default();
        assert_eq!(
            format_arg_doc("foo", None, &config),
            vec!["    /// * `foo`\n".to_string()]
        );
        assert_eq!(
            format_arg_doc("foo", Some(&Doc::new("bar".to_string())), &config),
            vec!["    /// * `foo`: bar\n".to_string()]
        );
        assert_eq!(
            format_arg_doc("foo", Some(&Doc::new("bar\nbaz".to_string())), &config),
            vec![
                "    /// * `foo`: bar\n".to_string(),
                "    ///     baz\n".to_string()
            ]
        );
        assert_eq!(
            format_arg_doc("foo", Some(&Doc::new("bar\n\nbaz".to_string())), &config),
            vec![
                "    /// * `foo`: bar\n".to_string(),
                "    ///\n".to_string(),
                "    ///     baz\n".to_string()
            ]
        );
    }

    #[test]
    fn test_apply_map_fn() {
        assert_eq!(apply_map_fn(None, "x", false), "x".to_string());
        assert_eq!(
            apply_map_fn(Some("Some"), "x", false),
            "Some(x)".to_string()
        );
        assert_eq!(
            apply_map_fn(Some("Some"), "x", true),
            "x.map(Some)".to_string()
        );
        assert_eq!(
            apply_map_fn(Some("|y|y+1"), "x", false),
            "(|y|y+1)(x)".to_string()
        );
        assert_eq!(
            apply_map_fn(Some("|y|y+1"), "x", true),
            "x.map(|y|y+1)".to_string()
        );
    }

    #[test]
    fn test_generate_method_inline_request_representation_container() {
        let input = Method {
            id: "create".to_string(),
            name: "POST".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![Representation::Definition(RepresentationDef {
                    media_type: Some("application/x-www-form-urlencoded".parse().unwrap()),
                    params: vec![Param {
                        id: None,
                        name: "tags".to_string(),
                        r#type: None,
                        style: ParamStyle::Query,
                        doc: None,
                        required: true,
                        repeating: false,
                        fixed: None,
                        path: None,
                        links: vec![],
                        options: None,
                        default: None,
                    }],
                    ..Default::default()
                })],
            },
            responses: vec![],
        };
        // The signature and the serializer must both see the method, so that they agree on
        // the type.
        let config = Config {
            override_type_name: Some(Box::new(|container, _, param, _| match container {
                ParamContainer::RequestRepresentation(m, _)
                    if m.id == "create" && param.name == "tags" =>
                {
                    Some("Vec<String>".to_string())
                }
                _ => None,
            })),
            ..Default::default()
        };
        let lines = generate_method(&input, "bar", &config, &HashMap::new());
        let signature = lines.iter().find(|l| l.contains("pub fn create")).unwrap();
        assert_eq!(
            signature.trim(),
            "pub fn create<'a>(&self, client: &'a dyn wadl::blocking::Client, tags: &[String]) -> std::result::Result<(), wadl::Error> {"
        );
        let append = lines.iter().find(|l| l.contains("append_pair")).unwrap();
        assert_eq!(
            append.trim(),
            "for value in tags { serializer.append_pair(\"tags\", &value.to_string()); }"
        );
    }

    #[test]
    fn test_generate_method() {
        let input = Method {
            id: "foo".to_string(),
            name: "GET".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![],
        };
        let config = Config::default();
        let lines = generate_method(&input, "bar", &config, &HashMap::new());
        assert_eq!(lines, vec![
        "    /// Retrieve the resource.\n".to_string(),
        "    ///\n".to_string(),
        "    pub fn foo<'a>(&self, client: &'a dyn wadl::blocking::Client) -> std::result::Result<(), wadl::Error> {\n".to_string(),
        "        let mut url_ = self.url().clone();\n".to_string(),
        "\n".to_string(),
        "        let mut req = client.request(reqwest::Method::GET, url_);\n".to_string(),
        "\n".to_string(),
        "        let resp = req.send()?;\n".to_string(),
        "        match resp.status() {\n".to_string(),
        "            s if s.is_success() => Ok(()),\n".to_string(),
        "            s => Err(wadl::Error::UnhandledStatus(s))\n".to_string(),
        "        }\n".to_string(),
        "    }\n".to_string(),
        "\n".to_string(),
    ]);
    }

    #[test]
    fn test_rust_type_for_response_text_plain() {
        // Test text/plain response returns String
        let response = Response {
            params: vec![],
            representations: vec![Representation::Definition(RepresentationDef {
                id: None,
                media_type: Some("text/plain".parse().unwrap()),
                element: None,
                profile: None,
                docs: vec![],
                params: vec![Param {
                    name: "return".to_string(),
                    r#type: Some(TypeName::xsd("string")),
                    style: ParamStyle::Plain,
                    required: false,
                    repeating: false,
                    fixed: None,
                    doc: None,
                    path: None,
                    id: None,
                    links: vec![],
                    options: None,
                    default: None,
                }],
            })],
            ..Default::default()
        };

        let method = Method {
            name: "POST".to_string(),
            id: "test".to_string(),
            docs: Vec::new(),
            request: Request::default(),
            responses: vec![response.clone()],
        };

        assert_eq!(
            rust_type_for_response(
                &method,
                &response,
                "test",
                &Config::default(),
                &HashMap::new()
            ),
            "String".to_string()
        );
    }

    #[test]
    fn test_rust_type_for_response_text_plain_with_headers() {
        // Test text/plain response with header params returns (String, ...)
        let response = Response {
            params: vec![
                Param {
                    id: Some("location".to_string()),
                    name: "Location".to_string(),
                    r#type: None,
                    style: ParamStyle::Header,
                    doc: None,
                    required: false,
                    repeating: false,
                    fixed: None,
                    path: None,
                    links: vec![],
                    options: None,
                    default: None,
                },
                Param {
                    id: Some("etag".to_string()),
                    name: "ETag".to_string(),
                    r#type: None,
                    style: ParamStyle::Header,
                    doc: None,
                    required: false,
                    repeating: false,
                    fixed: None,
                    path: None,
                    links: vec![],
                    options: None,
                    default: None,
                },
            ],
            representations: vec![Representation::Definition(RepresentationDef {
                id: None,
                media_type: Some("text/plain".parse().unwrap()),
                element: None,
                profile: None,
                docs: vec![],
                params: vec![Param {
                    name: "return".to_string(),
                    r#type: Some(TypeName::xsd("string")),
                    style: ParamStyle::Plain,
                    required: false,
                    repeating: false,
                    fixed: None,
                    doc: None,
                    path: None,
                    id: None,
                    links: vec![],
                    options: None,
                    default: None,
                }],
            })],
            ..Default::default()
        };

        let method = Method {
            name: "POST".to_string(),
            id: "test".to_string(),
            docs: Vec::new(),
            request: Request::default(),
            responses: vec![response.clone()],
        };

        // Should return tuple with String first, then header params (wrapped in Option since required=false)
        assert_eq!(
            rust_type_for_response(
                &method,
                &response,
                "test",
                &Config::default(),
                &HashMap::new()
            ),
            "(String, Option<String>, Option<String>)".to_string()
        );
    }

    #[test]
    fn test_generate_method_text_plain_response() {
        let input = Method {
            id: "getArchiveSubscriptionURL".to_string(),
            name: "POST".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![Response {
                status: None,
                docs: vec![],
                params: vec![],
                representations: vec![Representation::Definition(RepresentationDef {
                    id: None,
                    media_type: Some("text/plain".parse().unwrap()),
                    element: None,
                    profile: None,
                    docs: vec![],
                    params: vec![Param {
                        name: "return".to_string(),
                        r#type: Some(TypeName::xsd("string")),
                        style: ParamStyle::Plain,
                        required: false,
                        repeating: false,
                        fixed: None,
                        doc: None,
                        path: None,
                        id: None,
                        links: vec![],
                        options: None,
                        default: None,
                    }],
                })],
            }],
        };
        let config = Config::default();
        let lines = generate_method(&input, "bar", &config, &HashMap::new());

        assert_eq!(lines, vec![
            "    /// Create the resource.\n".to_string(),
            "    ///\n".to_string(),
            "    ///\n".to_string(),
            "    /// # Returns\n".to_string(),
            "    /// Returns `String` on success, or an error if the request fails.\n".to_string(),
            "    pub fn get_archive_subscription_url<'a>(&self, client: &'a dyn wadl::blocking::Client) -> std::result::Result<String, wadl::Error> {\n".to_string(),
            "        let mut url_ = self.url().clone();\n".to_string(),
            "\n".to_string(),
            "        let mut req = client.request(reqwest::Method::POST, url_);\n".to_string(),
            "        req = req.header(reqwest::header::ACCEPT, \"text/plain\");\n".to_string(),
            "\n".to_string(),
            "        let resp = req.send()?;\n".to_string(),
            "        match resp.status() {\n".to_string(),
            "            s if s.is_success() => {\n".to_string(),
            "                let content_type: Option<mime::Mime> = resp.headers().get(reqwest::header::CONTENT_TYPE).map(|x| -> std::result::Result<_, wadl::Error> { Ok(x.to_str()?.parse()?) }).transpose()?;\n".to_string(),
            "                match content_type.as_ref().map(|x| x.essence_str()) {\n".to_string(),
            "                    Some(\"text/plain\") => {\n".to_string(),
            "                             Ok(resp.text()?)\n".to_string(),
            "                        }\n".to_string(),
            "                    _ => { Err(wadl::Error::UnhandledContentType(content_type)) }\n".to_string(),
            "                }\n".to_string(),
            "            }\n".to_string(),
            "            s => Err(wadl::Error::UnhandledStatus(s))\n".to_string(),
            "        }\n".to_string(),
            "    }\n".to_string(),
            "\n".to_string(),
        ]);
    }

    #[test]
    fn test_generate_method_text_plain_response_with_headers() {
        let input = Method {
            id: "getTextWithHeaders".to_string(),
            name: "GET".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![Response {
                status: None,
                docs: vec![],
                params: vec![Param {
                    id: Some("location".to_string()),
                    name: "Location".to_string(),
                    r#type: None,
                    style: ParamStyle::Header,
                    doc: None,
                    required: false,
                    repeating: false,
                    fixed: None,
                    path: None,
                    links: vec![Link {
                        relation: None,
                        reverse_relation: None,
                        resource_type: Some("http://example.com/#foo".parse().unwrap()),
                        doc: None,
                    }],
                    options: None,
                    default: None,
                }],
                representations: vec![Representation::Definition(RepresentationDef {
                    id: None,
                    media_type: Some("text/plain".parse().unwrap()),
                    element: None,
                    profile: None,
                    docs: vec![],
                    params: vec![Param {
                        name: "return".to_string(),
                        r#type: Some(TypeName::xsd("string")),
                        style: ParamStyle::Plain,
                        required: false,
                        repeating: false,
                        fixed: None,
                        doc: None,
                        path: None,
                        id: None,
                        links: vec![],
                        options: None,
                        default: None,
                    }],
                })],
            }],
        };
        let config = Config::default();
        let lines = generate_method(&input, "bar", &config, &HashMap::new());

        // Should return a tuple: (String, Option<Foo>) where Foo is from the resource type link
        assert_eq!(lines, vec![
            "    /// Retrieve the resource.\n".to_string(),
            "    ///\n".to_string(),
            "    ///\n".to_string(),
            "    /// # Returns\n".to_string(),
            "    /// Returns `(String, Option<Foo>)` on success, or an error if the request fails.\n".to_string(),
            "    pub fn get_text_with_headers<'a>(&self, client: &'a dyn wadl::blocking::Client) -> std::result::Result<(String, Option<Foo>), wadl::Error> {\n".to_string(),
            "        let mut url_ = self.url().clone();\n".to_string(),
            "\n".to_string(),
            "        let mut req = client.request(reqwest::Method::GET, url_);\n".to_string(),
            "        req = req.header(reqwest::header::ACCEPT, \"text/plain\");\n".to_string(),
            "\n".to_string(),
            "        let resp = req.send()?;\n".to_string(),
            "        match resp.status() {\n".to_string(),
            "            s if s.is_success() => {\n".to_string(),
            "                let content_type: Option<mime::Mime> = resp.headers().get(reqwest::header::CONTENT_TYPE).map(|x| -> std::result::Result<_, wadl::Error> { Ok(x.to_str()?.parse()?) }).transpose()?;\n".to_string(),
            "                match content_type.as_ref().map(|x| x.essence_str()) {\n".to_string(),
            "                    Some(\"text/plain\") => {\n".to_string(),
            "                        let header_0 = resp.headers().get(\"Location\").map(|x| -> std::result::Result<_, wadl::Error> { Ok(Foo(x.to_str()?.parse()?)) }).transpose()?;\n".to_string(),
            "                             Ok((resp.text()?, header_0))\n".to_string(),
            "                        }\n".to_string(),
            "                    _ => { Err(wadl::Error::UnhandledContentType(content_type)) }\n".to_string(),
            "                }\n".to_string(),
            "            }\n".to_string(),
            "            s => Err(wadl::Error::UnhandledStatus(s))\n".to_string(),
            "        }\n".to_string(),
            "    }\n".to_string(),
            "\n".to_string(),
        ]);
    }

    #[test]
    fn test_generate_method_header_response_params() {
        let header = |name: &str, r#type: Option<TypeName>, required: bool| Param {
            id: None,
            name: name.to_string(),
            r#type,
            style: ParamStyle::Header,
            doc: None,
            required,
            repeating: false,
            fixed: None,
            path: None,
            links: vec![],
            options: None,
            default: None,
        };
        let mut location = header("Location", None, true);
        location.links = vec![Link {
            relation: None,
            reverse_relation: None,
            resource_type: Some("http://example.com/#foo".parse().unwrap()),
            doc: None,
        }];
        let input = Method {
            id: "create".to_string(),
            name: "POST".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![Response {
                status: None,
                docs: vec![],
                params: vec![
                    location,
                    header("ETag", Some(TypeName::xsd("string")), true),
                    header("Retry-After", Some(TypeName::xsd("int")), false),
                ],
                representations: vec![],
            }],
        };
        let lines = generate_method(&input, "bar", &Config::default(), &HashMap::new());
        let ok_line = lines
            .iter()
            .find(|l| l.trim_start().starts_with("Ok("))
            .unwrap();
        assert_eq!(
            ok_line.trim(),
            concat!(
                "Ok(({ let x = resp.headers().get(\"Location\").ok_or_else(|| wadl::Error::MissingHeader(\"Location\".to_string()))?; Foo(x.to_str()?.parse()?) }, ",
                "{ let x = resp.headers().get(\"ETag\").ok_or_else(|| wadl::Error::MissingHeader(\"ETag\".to_string()))?; x.to_str()?.parse::<String>().map_err(|e| wadl::Error::InvalidHeader(\"ETag\".to_string(), Box::new(e)))? }, ",
                "resp.headers().get(\"Retry-After\").map(|x| -> std::result::Result<_, wadl::Error> { Ok(x.to_str()?.parse::<i32>().map_err(|e| wadl::Error::InvalidHeader(\"Retry-After\".to_string(), Box::new(e)))?) }).transpose()?))"
            )
        );
    }

    #[test]
    fn test_generate_method_text_plain_response_async() {
        let input = Method {
            id: "getArchiveSubscriptionURL".to_string(),
            name: "POST".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![Response {
                status: None,
                docs: vec![],
                params: vec![],
                representations: vec![Representation::Definition(RepresentationDef {
                    id: None,
                    media_type: Some("text/plain".parse().unwrap()),
                    element: None,
                    profile: None,
                    docs: vec![],
                    params: vec![Param {
                        name: "return".to_string(),
                        r#type: Some(TypeName::xsd("string")),
                        style: ParamStyle::Plain,
                        required: false,
                        repeating: false,
                        fixed: None,
                        doc: None,
                        path: None,
                        id: None,
                        links: vec![],
                        options: None,
                        default: None,
                    }],
                })],
            }],
        };
        let config = Config {
            r#async: true,
            ..Default::default()
        };
        let lines = generate_method(&input, "bar", &config, &HashMap::new());

        // Verify it uses .await for async
        assert_eq!(lines, vec![
            "    /// Create the resource.\n".to_string(),
            "    ///\n".to_string(),
            "    ///\n".to_string(),
            "    /// # Returns\n".to_string(),
            "    /// Returns `String` on success, or an error if the request fails.\n".to_string(),
            "    pub async fn get_archive_subscription_url<'a>(&self, client: &'a dyn wadl::r#async::Client) -> std::result::Result<String, wadl::Error> {\n".to_string(),
            "        let mut url_ = self.url().clone();\n".to_string(),
            "\n".to_string(),
            "        let mut req = client.request(reqwest::Method::POST, url_).await;\n".to_string(),
            "        req = req.header(reqwest::header::ACCEPT, \"text/plain\");\n".to_string(),
            "\n".to_string(),
            "        let resp = req.send().await?;\n".to_string(),
            "        match resp.status() {\n".to_string(),
            "            s if s.is_success() => {\n".to_string(),
            "                let content_type: Option<mime::Mime> = resp.headers().get(reqwest::header::CONTENT_TYPE).map(|x| -> std::result::Result<_, wadl::Error> { Ok(x.to_str()?.parse()?) }).transpose()?;\n".to_string(),
            "                match content_type.as_ref().map(|x| x.essence_str()) {\n".to_string(),
            "                    Some(\"text/plain\") => {\n".to_string(),
            "                             Ok(resp.text().await?)\n".to_string(),
            "                        }\n".to_string(),
            "                    _ => { Err(wadl::Error::UnhandledContentType(content_type)) }\n".to_string(),
            "                }\n".to_string(),
            "            }\n".to_string(),
            "            s => Err(wadl::Error::UnhandledStatus(s))\n".to_string(),
            "        }\n".to_string(),
            "    }\n".to_string(),
            "\n".to_string(),
        ]);
    }

    #[test]
    fn test_generate_resource_type() {
        let input = ResourceType {
            id: "foo".to_string(),
            docs: vec![],
            methods: vec![],
            query_type: mime::APPLICATION_JSON,
            params: vec![],
            subresources: vec![],
        };
        let config = Config::default();
        let lines = generate_resource_type(&input, &config, &HashMap::new());
        assert_eq!(
            lines,
            vec![
                "pub struct Foo (reqwest::Url);\n".to_string(),
                "\n".to_string(),
                "impl Foo {\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "impl wadl::Resource for Foo {\n".to_string(),
                "    fn url(&self) -> &reqwest::Url {\n".to_string(),
                "        &self.0\n".to_string(),
                "    }\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_generate_resource_with_path() {
        let input = Resource {
            id: None,
            path: Some("test-path".to_string()),
            r#type: vec![],
            docs: vec![],
            methods: vec![],
            query_type: mime::APPLICATION_JSON,
            params: vec![],
            subresources: vec![],
        };
        let base_url = Url::parse("http://example.com/api").unwrap();
        let config = Config::default();
        let lines = generate_resource(&input, Some(&base_url), &config, &HashMap::new());

        assert_eq!(
            lines,
            vec![
                "pub struct TestPathResource (reqwest::Url);\n".to_string(),
                "\n".to_string(),
                "impl TestPathResource {\n".to_string(),
                "    pub fn new() -> Self {\n        Self(reqwest::Url::parse(\"http://example.com/test-path\").expect(\"Valid URL from WADL\"))\n    }\n".to_string(),
                "\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "impl wadl::Resource for TestPathResource {\n".to_string(),
                "    fn url(&self) -> &reqwest::Url {\n".to_string(),
                "        &self.0\n".to_string(),
                "    }\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_generate_resource_with_id() {
        let input = Resource {
            id: Some("my-resource".to_string()),
            path: Some("path".to_string()),
            r#type: vec![],
            docs: vec![],
            methods: vec![],
            query_type: mime::APPLICATION_JSON,
            params: vec![],
            subresources: vec![],
        };
        let base_url = Url::parse("http://example.com").unwrap();
        let config = Config::default();
        let lines = generate_resource(&input, Some(&base_url), &config, &HashMap::new());

        assert_eq!(
            lines,
            vec![
                "pub struct MyResourceResource (reqwest::Url);\n".to_string(),
                "\n".to_string(),
                "impl MyResourceResource {\n".to_string(),
                "    pub fn new() -> Self {\n        Self(reqwest::Url::parse(\"http://example.com/path\").expect(\"Valid URL from WADL\"))\n    }\n".to_string(),
                "\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "impl wadl::Resource for MyResourceResource {\n".to_string(),
                "    fn url(&self) -> &reqwest::Url {\n".to_string(),
                "        &self.0\n".to_string(),
                "    }\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_generate_resource_without_id_or_path() {
        let input = Resource {
            id: None,
            path: None,
            r#type: vec![],
            docs: vec![],
            methods: vec![],
            query_type: mime::APPLICATION_JSON,
            params: vec![],
            subresources: vec![],
        };
        let config = Config::default();
        let lines = generate_resource(&input, None, &config, &HashMap::new());

        // Should return empty when no id or path
        assert_eq!(lines, Vec::<String>::new());
    }

    #[test]
    fn test_generate_resource_with_empty_path() {
        let input = Resource {
            id: None,
            path: Some("/".to_string()),
            r#type: vec![],
            docs: vec![],
            methods: vec![],
            query_type: mime::APPLICATION_JSON,
            params: vec![],
            subresources: vec![],
        };
        let base_url = Url::parse("http://example.com").unwrap();
        let config = Config::default();
        let lines = generate_resource(&input, Some(&base_url), &config, &HashMap::new());

        // Should return empty when path becomes empty after trimming
        assert_eq!(lines, Vec::<String>::new());
    }

    #[test]
    fn test_generate_resources() {
        let input = Resources {
            base: Some(Url::parse("http://api.example.com").unwrap()),
            resources: vec![Resource {
                id: None,
                path: Some("users".to_string()),
                r#type: vec![],
                docs: vec![],
                methods: vec![],
                query_type: mime::APPLICATION_JSON,
                params: vec![],
                subresources: vec![],
            }],
        };
        let config = Config::default();
        let lines = generate_resources(&input, &config, &HashMap::new());

        assert_eq!(
            lines,
            vec![
                "pub struct UsersResource (reqwest::Url);\n".to_string(),
                "\n".to_string(),
                "impl UsersResource {\n".to_string(),
                "    pub fn new() -> Self {\n        Self(reqwest::Url::parse(\"http://api.example.com/users\").expect(\"Valid URL from WADL\"))\n    }\n".to_string(),
                "\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "impl wadl::Resource for UsersResource {\n".to_string(),
                "    fn url(&self) -> &reqwest::Url {\n".to_string(),
                "        &self.0\n".to_string(),
                "    }\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_generate_resource_with_subresources() {
        let input = Resource {
            id: Some("parent".to_string()),
            path: Some("parent".to_string()),
            r#type: vec![],
            docs: vec![],
            methods: vec![],
            query_type: mime::APPLICATION_JSON,
            params: vec![],
            subresources: vec![Resource {
                id: Some("child".to_string()),
                path: Some("child".to_string()),
                r#type: vec![],
                docs: vec![],
                methods: vec![],
                query_type: mime::APPLICATION_JSON,
                params: vec![],
                subresources: vec![],
            }],
        };
        let base_url = Url::parse("http://example.com").unwrap();
        let config = Config::default();
        let lines = generate_resource(&input, Some(&base_url), &config, &HashMap::new());

        assert_eq!(
            lines,
            vec![
                "pub struct ParentResource (reqwest::Url);\n".to_string(),
                "\n".to_string(),
                "impl ParentResource {\n".to_string(),
                "    pub fn new() -> Self {\n        Self(reqwest::Url::parse(\"http://example.com/parent\").expect(\"Valid URL from WADL\"))\n    }\n".to_string(),
                "\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "impl wadl::Resource for ParentResource {\n".to_string(),
                "    fn url(&self) -> &reqwest::Url {\n".to_string(),
                "        &self.0\n".to_string(),
                "    }\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "pub struct ChildResource (reqwest::Url);\n".to_string(),
                "\n".to_string(),
                "impl ChildResource {\n".to_string(),
                "    pub fn new() -> Self {\n        Self(reqwest::Url::parse(\"http://example.com/child\").expect(\"Valid URL from WADL\"))\n    }\n".to_string(),
                "\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "impl wadl::Resource for ChildResource {\n".to_string(),
                "    fn url(&self) -> &reqwest::Url {\n".to_string(),
                "        &self.0\n".to_string(),
                "    }\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
            ]
        );
    }

    #[test]
    fn test_method_with_no_responses() {
        // Test that a method with no responses uses DEFAULT_RESPONSE and passes assertion
        let method = Method {
            id: "test-method".to_string(),
            name: "GET".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![],
        };

        let config = Config::default();
        let result = generate_method_representation(&method, "parent", &config, &HashMap::new());

        // Should succeed without panicking
        assert!(!result.is_empty());
    }

    #[test]
    fn test_method_with_one_success_response() {
        // Test that a method with one success response (200) passes assertion
        let method = Method {
            id: "test-method".to_string(),
            name: "GET".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![Response {
                docs: vec![],
                params: vec![],
                status: Some(200),
                representations: vec![],
            }],
        };

        let config = Config::default();
        let result = generate_method_representation(&method, "parent", &config, &HashMap::new());

        // Should succeed without panicking
        assert!(!result.is_empty());
    }

    #[test]
    fn test_method_with_success_response_no_status() {
        // Test that a method with one response (no status specified) passes assertion
        let method = Method {
            id: "test-method".to_string(),
            name: "GET".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![Response {
                docs: vec![],
                params: vec![],
                status: None,
                representations: vec![],
            }],
        };

        let config = Config::default();
        let result = generate_method_representation(&method, "parent", &config, &HashMap::new());

        // Should succeed without panicking
        assert!(!result.is_empty());
    }

    #[test]
    fn test_method_with_success_and_error_responses() {
        // Test that a method with one success response and one error response passes assertion
        let method = Method {
            id: "test-method".to_string(),
            name: "GET".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![
                Response {
                    docs: vec![],
                    params: vec![],
                    status: Some(200),
                    representations: vec![],
                },
                Response {
                    docs: vec![],
                    params: vec![],
                    status: Some(400),
                    representations: vec![],
                },
            ],
        };

        let config = Config::default();
        let result = generate_method_representation(&method, "parent", &config, &HashMap::new());

        // Should succeed without panicking - only success responses are counted
        let status_arms = result
            .iter()
            .filter(|l| l.contains("s.as_u16()"))
            .map(|l| l.trim())
            .collect::<Vec<_>>();
        assert_eq!(
            status_arms,
            vec!["s if s.as_u16() == 200 => {", "s if s.as_u16() == 400 => {"]
        );
    }

    #[test]
    #[should_panic(expected = "expected 1 success response")]
    fn test_method_with_multiple_success_responses_panics() {
        // Test that a method with multiple success responses (200 and 201) triggers assertion
        let method = Method {
            id: "test-method".to_string(),
            name: "GET".to_string(),
            docs: vec![],
            request: Request {
                docs: vec![],
                params: vec![],
                representations: vec![],
            },
            responses: vec![
                Response {
                    docs: vec![],
                    params: vec![],
                    status: Some(200),
                    representations: vec![],
                },
                Response {
                    docs: vec![],
                    params: vec![],
                    status: Some(201),
                    representations: vec![],
                },
            ],
        };

        let config = Config::default();
        // This should panic with "expected 1 success response for test_method, found 2"
        generate_method_representation(&method, "parent", &config, &HashMap::new());
    }

    #[test]
    fn test_generate_representation_param_default() {
        let input = RepresentationDef {
            media_type: Some("application/json".parse().unwrap()),
            element: None,
            profile: None,
            docs: vec![],
            id: Some("person".to_string()),
            params: vec![
                Param {
                    name: "name".to_string(),
                    r#type: Some(TypeName {
                        namespace: None,
                        name: "string".to_string(),
                    }),
                    style: ParamStyle::Plain,
                    required: true,
                    doc: Some(Doc::new("The name of the person".to_string())),
                    path: None,
                    id: None,
                    repeating: false,
                    fixed: None,
                    links: vec![],
                    options: None,
                    default: Some("John Doe".to_string()),
                },
                Param {
                    name: "age".to_string(),
                    r#type: Some(TypeName {
                        namespace: Some(XSD_NS.to_string()),
                        name: "int".to_string(),
                    }),
                    required: false,
                    doc: Some(Doc::new("The age of the person".to_string())),
                    style: ParamStyle::Query,
                    path: None,
                    id: None,
                    repeating: false,
                    fixed: None,
                    links: vec![],
                    options: None,
                    default: None,
                },
            ],
        };

        let config = Config::default();

        let lines = generate_representation_struct_json(&input, &config, &HashMap::new());

        assert_eq!(
            lines,
            vec![
                "/// Representation of the `person` resource\n".to_string(),
                "#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]\n"
                    .to_string(),
                "pub struct Person {\n".to_string(),
                "    // was: string\n".to_string(),
                "    /// The name of the person\n".to_string(),
                "    pub name: String,\n".to_string(),
                "\n".to_string(),
                "    // was: xsd:int\n".to_string(),
                "    /// The age of the person\n".to_string(),
                "    pub age: Option<i32>,\n".to_string(),
                "\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),

                "impl Default for Person {\n".to_string(),
                "    fn default() -> Self {\n".to_string()
                , "        Self {\n".to_string(),
                "            name: \"John Doe\".parse().expect(\"error parsing default value for name\"),\n".to_string(),
                "            age: Default::default(),\n".to_string(),
                "        }\n".to_string(),
                "    }\n".to_string(),
                "}\n".to_string(),
                "\n".to_string(),
                "\n".to_string(),
            ]
        );
    }
}
