//! Registry driven value conversion for scene migration.

use std::any::TypeId;

use bevy::reflect::{
    ReflectDeserialize, ReflectSerialize, Type, TypeInfo,
    enums::{EnumInfo, VariantInfo},
    std_traits::ReflectDefault,
};

use super::ron_ast::{self, Node};
use super::{Change, Migrator};

/// Fields that were renamed between Bevy versions: (type name, old field, new field).
const FIELD_ALIASES: &[(&str, &str, &str)] = &[
    ("DirectionalLight", "shadows_enabled", "shadow_maps_enabled"),
    ("PointLight", "shadows_enabled", "shadow_maps_enabled"),
    ("SpotLight", "shadows_enabled", "shadow_maps_enabled"),
];

/// Types with a custom serde form that is a single string, and the old field it came from.
///
/// Their shape isn't visible in the type info, so it has to be stated here.
const STRING_FROM_FIELD: &[(&str, &str)] = &[("Name", "name")];

/// Enum variants that were renamed between Bevy versions: (old, new).
const VARIANT_ALIASES: &[(&str, &str)] = &[("Rgba", "Srgba"), ("RgbaLinear", "LinearRgba")];

/// Variant names a `true` is mapped to, best match first.
const TRUE_VARIANTS: &[&str] = &["Auto", "On", "Enabled", "Enable", "Always", "Yes", "True"];

/// Variant names a `false` is mapped to, best match first.
const FALSE_VARIANTS: &[&str] = &["Off", "Disabled", "Disable", "Never", "No", "False", "None"];

/// Short text for the report.
fn brief(node: &Node) -> String {
    match node {
        Node::Tuple { name, .. } => format!("{}(..)", name.as_deref().unwrap_or("tuple")),
        Node::Struct { name, .. } => format!("{}{{..}}", name.as_deref().unwrap_or("struct")),
        Node::List(_) => "list".into(),
        Node::Map(_) => "map".into(),
        scalar => ron_ast::print(scalar).trim().to_string(),
    }
}

/// Last segment of a type path.
fn short_name(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// True when the number text has no fraction or exponent.
fn is_integer_text(text: &str) -> bool {
    let digits = text.trim_start_matches(['-', '+']);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || b == b'_')
}

/// Integer text for a float whose fraction is zero.
fn integral_text(text: &str) -> Option<String> {
    let value: f64 = text.replace('_', "").parse().ok()?;
    if !value.is_finite() || value.fract() != 0.0 || value.abs() > 9.0e15 {
        return None;
    }
    Some(format!("{}", value as i64))
}

/// How a serde-driven type writes itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SerdeShape {
    /// `(1.0, 2.0)`
    Positional,
    /// `(x: 1.0, y: 2.0)`
    Named,
}

impl Migrator<'_> {
    /// Learns whether a serde-driven type is written positionally by serializing its default.
    ///
    /// Reflection can't see this, but the type's own serializer can show it.
    fn serde_shape(&mut self, type_id: TypeId) -> Option<SerdeShape> {
        if let Some(known) = self.shapes.get(&type_id) {
            return *known;
        }

        let shape = self.probe_serde_shape(type_id);
        self.shapes.insert(type_id, shape);
        shape
    }

    fn probe_serde_shape(&self, type_id: TypeId) -> Option<SerdeShape> {
        let registration = self.registry.get(type_id)?;
        let value = registration.data::<ReflectDefault>()?.default();
        let serializable = registration
            .data::<ReflectSerialize>()?
            .get_serializable(&*value);
        let text = ron::to_string(&*serializable).ok()?;
        match ron_ast::parse(&text).ok()? {
            Node::Tuple { name: None, .. } => Some(SerdeShape::Positional),
            Node::Struct { .. } => Some(SerdeShape::Named),
            _ => None,
        }
    }

    /// Converts `node` to what `type_id` expects now, or `None` when no safe conversion exists.
    pub(crate) fn coerce(&mut self, node: Node, type_id: TypeId, at: &str) -> Option<Node> {
        let registry = self.registry;
        let Some(registration) = registry.get(type_id) else {
            return Some(node);
        };
        let info = registration.type_info();
        let ident = info.type_path_table().ident().unwrap_or("");

        if let Some((_, field)) = STRING_FROM_FIELD.iter().find(|(name, _)| *name == ident) {
            return self.string_from_field(node, field, at);
        }

        // A custom serde form hides the real shape, so only the hint tables may touch it
        let serde_driven = registration.data::<ReflectDeserialize>().is_some();

        match info {
            TypeInfo::Struct(struct_info) => {
                if serde_driven {
                    if self.serde_shape(type_id) != Some(SerdeShape::Positional) {
                        return Some(node);
                    }
                    return Some(self.positional_from_named(node, struct_info, at));
                }
                // `()` is how unit structs, and structs left with no fields, are written
                let node = match node {
                    Node::Tuple { name, items } if items.is_empty() => Node::Struct {
                        name,
                        fields: Vec::new(),
                    },
                    other => other,
                };
                let Node::Struct { name, fields } = node else {
                    return None;
                };
                let lookup = |field: &str| struct_info.field(field).map(|f| *f.ty());
                let fields = self.coerce_fields(fields, ident, at, &lookup);
                Some(Node::Struct { name, fields })
            }
            TypeInfo::TupleStruct(tuple_info) => {
                if serde_driven {
                    return Some(node);
                }
                let field_types: Vec<Type> = (0..tuple_info.field_len())
                    .filter_map(|i| tuple_info.field_at(i).map(|f| *f.ty()))
                    .collect();
                self.coerce_tuple_like(node, &field_types, at)
            }
            TypeInfo::Tuple(tuple_info) => {
                let field_types: Vec<Type> = (0..tuple_info.field_len())
                    .filter_map(|i| tuple_info.field_at(i).map(|f| *f.ty()))
                    .collect();
                self.coerce_tuple_like(node, &field_types, at)
            }
            TypeInfo::Enum(enum_info) => self.coerce_enum(node, enum_info, at),
            TypeInfo::List(list_info) => self.coerce_items(node, list_info.item_ty().id(), at),
            TypeInfo::Array(array_info) => self.coerce_items(node, array_info.item_ty().id(), at),
            TypeInfo::Map(map_info) => {
                let Node::Map(entries) = node else {
                    return Some(node);
                };
                let mut out = Vec::with_capacity(entries.len());
                for (key, value) in entries {
                    let key = self.coerce(key, map_info.key_ty().id(), at)?;
                    let value = self.coerce(value, map_info.value_ty().id(), at)?;
                    out.push((key, value));
                }
                Some(Node::Map(out))
            }
            TypeInfo::Opaque(_) => self.coerce_primitive(node, info.type_path(), at),
            _ => Some(node),
        }
    }

    /// Serde-driven structs such as `Vec3` are written positionally now: `(x: 1, y: 2)` is `(1, 2)`.
    fn positional_from_named(
        &mut self,
        node: Node,
        info: &bevy::reflect::structs::StructInfo,
        at: &str,
    ) -> Node {
        let Node::Struct { name: None, fields } = &node else {
            return node;
        };
        let matches_exactly = fields.len() == info.field_len()
            && fields.iter().all(|(name, _)| info.field(name).is_some());
        if !matches_exactly {
            return node;
        }

        let Node::Struct { fields, .. } = node else {
            unreachable!();
        };
        let mut items = Vec::with_capacity(fields.len());
        for field in info.iter() {
            let Some((_, value)) = fields.iter().find(|(name, _)| name == field.name()) else {
                continue;
            };
            let here = format!("{at}.{}", field.name());
            let value = self
                .coerce(value.clone(), field.ty().id(), &here)
                .unwrap_or_else(|| value.clone());
            items.push(value);
        }
        self.changes.push(Change::Converted {
            at: at.to_string(),
            from: "named fields".into(),
            to: "positional".into(),
        });
        Node::Tuple { name: None, items }
    }

    /// Renames a variant that changed name, when the old one is gone and the new one exists.
    fn alias_variant(&mut self, node: Node, enum_info: &EnumInfo, at: &str) -> Node {
        let current = match &node {
            Node::Ident(name) => name,
            Node::Tuple { name: Some(name), .. } | Node::Struct { name: Some(name), .. } => name,
            _ => return node,
        };
        if enum_info.variant(current).is_some() {
            return node;
        }
        let Some((_, new)) = VARIANT_ALIASES
            .iter()
            .find(|(old, new)| old == current && enum_info.variant(new).is_some())
        else {
            return node;
        };

        self.changes.push(Change::Converted {
            at: at.to_string(),
            from: current.clone(),
            to: (*new).to_string(),
        });
        let new = (*new).to_string();
        match node {
            Node::Ident(_) => Node::Ident(new),
            Node::Tuple { items, .. } => Node::Tuple { name: Some(new), items },
            Node::Struct { fields, .. } => Node::Struct { name: Some(new), fields },
            other => other,
        }
    }

    /// Looks fields up on the new type: drops removed ones, applies renames, converts values.
    fn coerce_fields(
        &mut self,
        fields: Vec<(String, Node)>,
        owner: &str,
        at: &str,
        lookup: &dyn Fn(&str) -> Option<Type>,
    ) -> Vec<(String, Node)> {
        let mut out = Vec::with_capacity(fields.len());
        for (name, value) in fields {
            let here = format!("{at}.{name}");

            let (target, ty) = if let Some(ty) = lookup(&name) {
                (name, ty)
            } else if let Some((new, ty)) = Self::alias(owner, &name)
                .and_then(|new| lookup(new).map(|ty| (new.to_string(), ty)))
            {
                self.changes.push(Change::RenamedField {
                    at: here.clone(),
                    to: new.clone(),
                });
                (new, ty)
            } else {
                self.changes.push(Change::DroppedField { at: here });
                continue;
            };

            match self.coerce(value, ty.id(), &here) {
                Some(converted) => out.push((target, converted)),
                None => self.changes.push(Change::ConversionFailed {
                    at: here,
                    reason: "no safe conversion".into(),
                }),
            }
        }
        out
    }

    fn alias(owner: &str, old: &str) -> Option<&'static str> {
        FIELD_ALIASES
            .iter()
            .find(|(ty, from, _)| *ty == owner && *from == old)
            .map(|(_, _, to)| *to)
    }

    /// Positional values: tuple structs and tuples.
    fn coerce_tuple_like(&mut self, node: Node, field_types: &[Type], at: &str) -> Option<Node> {
        match node {
            Node::Tuple { name, items } => {
                // Extra items are dropped, missing ones take their default
                let mut out = Vec::new();
                for (index, item) in items.into_iter().enumerate() {
                    let Some(ty) = field_types.get(index) else {
                        self.changes.push(Change::DroppedField {
                            at: format!("{at}.{index}"),
                        });
                        continue;
                    };
                    out.push(self.coerce(item, ty.id(), &format!("{at}.{index}"))?);
                }
                Some(Node::Tuple { name, items: out })
            }
            // Old struct form into a newtype: keep the one field that converts
            Node::Struct { fields, .. } if field_types.len() == 1 => {
                let mut winners = Vec::new();
                for (name, value) in fields {
                    let mark = self.changes.len();
                    let here = format!("{at}.{name}");
                    if let Some(node) = self.coerce(value, field_types[0].id(), &here) {
                        winners.push((name, node, self.changes.split_off(mark)));
                    }
                    self.changes.truncate(mark);
                }
                if winners.len() != 1 {
                    return None;
                }
                let (name, node, changes) = winners.remove(0);
                self.changes.extend(changes);
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from: format!("struct field {name}"),
                    to: "newtype".into(),
                });
                Some(Node::Tuple {
                    name: None,
                    items: vec![node],
                })
            }
            // A bare value into a newtype
            scalar if field_types.len() == 1 => {
                let from = brief(&scalar);
                let inner = self.coerce(scalar, field_types[0].id(), at)?;
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from,
                    to: "newtype".into(),
                });
                Some(Node::Tuple {
                    name: None,
                    items: vec![inner],
                })
            }
            _ => None,
        }
    }

    fn coerce_items(&mut self, node: Node, item_type: TypeId, at: &str) -> Option<Node> {
        let Node::List(items) = node else {
            return Some(node);
        };
        let mut out = Vec::with_capacity(items.len());
        for (index, item) in items.into_iter().enumerate() {
            out.push(self.coerce(item, item_type, &format!("{at}[{index}]"))?);
        }
        Some(Node::List(out))
    }

    fn coerce_enum(
        &mut self,
        node: Node,
        enum_info: &EnumInfo,
        at: &str,
    ) -> Option<Node> {
        if enum_info.type_path().starts_with("core::option::Option<") {
            return self.coerce_option(node, enum_info, at);
        }

        let node = self.alias_variant(node, enum_info, at);

        match node {
            Node::Bool(value) => {
                let candidates = if value { TRUE_VARIANTS } else { FALSE_VARIANTS };
                let variant = candidates.iter().find(|name| {
                    matches!(enum_info.variant(name), Some(VariantInfo::Unit(_)))
                })?;
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from: value.to_string(),
                    to: (*variant).to_string(),
                });
                Some(Node::Ident((*variant).to_string()))
            }
            Node::Ident(name) => {
                if enum_info.variant(&name).is_some() {
                    return Some(Node::Ident(name));
                }
                // Same variant, different capitalisation
                let renamed = enum_info
                    .variant_names()
                    .iter()
                    .find(|v| v.eq_ignore_ascii_case(&name))?;
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from: name,
                    to: (*renamed).to_string(),
                });
                Some(Node::Ident((*renamed).to_string()))
            }
            Node::Tuple {
                name: Some(variant),
                items,
            } => {
                let Some(VariantInfo::Tuple(tuple)) = enum_info.variant(&variant) else {
                    return None;
                };
                let field_types: Vec<Type> = (0..tuple.field_len())
                    .filter_map(|i| tuple.field_at(i).map(|f| *f.ty()))
                    .collect();
                self.coerce_tuple_like(
                    Node::Tuple {
                        name: Some(variant),
                        items,
                    },
                    &field_types,
                    at,
                )
            }
            Node::Struct {
                name: Some(variant),
                fields,
            } => {
                match enum_info.variant(&variant) {
                    Some(VariantInfo::Struct(struct_variant)) => {
                        let lookup = |field: &str| struct_variant.field(field).map(|f| *f.ty());
                        let owner = variant.clone();
                        let fields = self.coerce_fields(fields, &owner, at, &lookup);
                        Some(Node::Struct {
                            name: Some(variant),
                            fields,
                        })
                    }
                    // The fields moved into a struct that the variant now wraps
                    Some(VariantInfo::Tuple(tuple)) if tuple.field_len() == 1 => {
                        let inner_type = *tuple.field_at(0)?.ty();
                        let inner = Node::Struct { name: None, fields };
                        let inner = self.coerce(inner, inner_type.id(), at)?;
                        self.changes.push(Change::Converted {
                            at: at.to_string(),
                            from: format!("{variant} struct variant"),
                            to: format!("{variant}(..)"),
                        });
                        Some(Node::Tuple {
                            name: Some(variant),
                            items: vec![inner],
                        })
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `Some(x)` and `None` stay, any other value is wrapped in `Some`.
    fn coerce_option(
        &mut self,
        node: Node,
        enum_info: &EnumInfo,
        at: &str,
    ) -> Option<Node> {
        let Some(VariantInfo::Tuple(some)) = enum_info.variant("Some") else {
            return Some(node);
        };
        let inner_type = *some.field_at(0)?.ty();

        match node {
            Node::Ident(ref name) if name == "None" => Some(node),
            Node::Tuple {
                name: Some(ref name),
                ref items,
            } if name == "Some" && items.len() == 1 => {
                let Node::Tuple { items, .. } = node else {
                    return None;
                };
                let inner = items.into_iter().next()?;
                Some(Node::some(self.coerce(inner, inner_type.id(), at)?))
            }
            other => {
                let from = brief(&other);
                let inner = self.coerce(other, inner_type.id(), at)?;
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from,
                    to: "Some(..)".into(),
                });
                Some(Node::some(inner))
            }
        }
    }

    /// Numbers, bools and strings against the primitive the field has now.
    fn coerce_primitive(&mut self, node: Node, type_path: &str, at: &str) -> Option<Node> {
        // A one item tuple is a wrapped value
        let node = match node {
            Node::Tuple { name: None, mut items } if items.len() == 1 => items.remove(0),
            other => other,
        };

        match (type_path, node) {
            ("f32" | "f64", Node::Number(text)) => {
                if !is_integer_text(&text) {
                    return Some(Node::Number(text));
                }
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from: text.clone(),
                    to: format!("{text}.0"),
                });
                Some(Node::Number(format!("{text}.0")))
            }
            (
                "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64"
                | "i128" | "isize",
                Node::Number(text),
            ) => {
                if is_integer_text(&text) {
                    return Some(Node::Number(text));
                }
                let whole = integral_text(&text)?;
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from: text,
                    to: whole.clone(),
                });
                Some(Node::Number(whole))
            }
            ("bool", Node::Bool(value)) => Some(Node::Bool(value)),
            ("bool", Node::Number(text)) if text == "0" || text == "1" => {
                let value = text == "1";
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from: text,
                    to: value.to_string(),
                });
                Some(Node::Bool(value))
            }
            ("f32" | "f64" | "bool" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8"
            | "i16" | "i32" | "i64" | "i128" | "isize", _) => None,
            ("alloc::string::String", node @ Node::Str(_)) => Some(node),
            ("alloc::string::String", _) => None,
            (_, node) => Some(node),
        }
    }

    /// Old struct form of a string type, such as `Name(hash: .., name: "x")`.
    fn string_from_field(&mut self, node: Node, field: &str, at: &str) -> Option<Node> {
        match node {
            Node::Str(_) => Some(node),
            Node::Struct { ref fields, .. } => {
                let value = fields.iter().find(|(n, _)| n == field)?.1.clone();
                let Node::Str(_) = value else {
                    return None;
                };
                self.changes.push(Change::Converted {
                    at: at.to_string(),
                    from: format!("struct field {field}"),
                    to: "string".into(),
                });
                Some(value)
            }
            Node::Tuple { mut items, .. } if items.len() == 1 => {
                let Node::Str(_) = items[0] else {
                    return None;
                };
                Some(items.remove(0))
            }
            _ => None,
        }
    }

    /// Moves between components that happened when Bevy reorganised them.
    ///
    /// Runs on the old names, before any type is resolved.
    pub(crate) fn apply_component_rules(&mut self, components: &mut Node) {
        let Node::Map(entries) = components else {
            return;
        };

        // Asset paths: Windows separators, and the glTF label split (`#Material0` is a
        // GltfMaterial now, the StandardMaterial is `#Material0/std`)
        for component in ["AssetMesh", "AssetMaterial"] {
            let Some(Node::Str(path)) =
                find_component(entries, component).and_then(|c| c.field_mut("path"))
            else {
                continue;
            };
            let mut fixed = path.replace('\\', "/");
            if component == "AssetMaterial" {
                if let Some(labelled) = standard_material_label(&fixed) {
                    fixed = labelled;
                }
            }
            if fixed != *path {
                self.changes.push(Change::Converted {
                    at: format!("{component}.path"),
                    from: path.clone(),
                    to: fixed.clone(),
                });
                *path = fixed;
            }
        }

        // Camera3d.clear_color lives on Camera now
        if let Some(value) = take_field(entries, "Camera3d", "clear_color") {
            let camera = find_component(entries, "Camera");
            match camera {
                Some(camera) if camera.field("clear_color").is_none() => {
                    if let Node::Struct { fields, .. } = camera {
                        fields.push(("clear_color".into(), value));
                        self.changes.push(Change::MovedField {
                            from: "Camera3d.clear_color".into(),
                            to: "Camera.clear_color".into(),
                        });
                    }
                }
                _ => self.changes.push(Change::DroppedField {
                    at: "Camera3d.clear_color".into(),
                }),
            }
        }

        // Camera.hdr is the Hdr marker component now
        if let Some(Node::Bool(hdr)) = take_field(entries, "Camera", "hdr") {
            if !hdr {
                self.changes.push(Change::Converted {
                    at: "Camera.hdr".into(),
                    from: "false".into(),
                    to: "no Hdr component".into(),
                });
                return;
            }
            let marker = match self.short_names.get("Hdr").map(Vec::as_slice) {
                Some([only]) => only.type_info().type_path().to_string(),
                _ => {
                    self.changes.push(Change::DroppedField {
                        at: "Camera.hdr".into(),
                    });
                    return;
                }
            };
            entries.push((
                Node::Str(marker),
                Node::Tuple {
                    name: None,
                    items: Vec::new(),
                },
            ));
            self.changes.push(Change::MovedField {
                from: "Camera.hdr".into(),
                to: "Hdr".into(),
            });
        }
    }
}

/// Points an old glTF material path at its `StandardMaterial` sub-asset.
///
/// Returns `None` when the path doesn't end in a plain `#Material<n>` label.
fn standard_material_label(path: &str) -> Option<String> {
    let (_, label) = path.rsplit_once('#')?;
    let index = label.strip_prefix("Material")?;
    if index.is_empty() || !index.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("{path}/std"))
}

/// Finds the component entry whose type path ends in `short`.
fn find_component<'a>(entries: &'a mut [(Node, Node)], short: &str) -> Option<&'a mut Node> {
    entries
        .iter_mut()
        .find(|(key, _)| key.as_str().is_some_and(|path| short_name(path) == short))
        .map(|(_, value)| value)
}

/// Removes `field` from the component named `short` and returns its value.
fn take_field(entries: &mut [(Node, Node)], short: &str, field: &str) -> Option<Node> {
    let Node::Struct { fields, .. } = find_component(entries, short)? else {
        return None;
    };
    let index = fields.iter().position(|(name, _)| name == field)?;
    Some(fields.remove(index).1)
}
