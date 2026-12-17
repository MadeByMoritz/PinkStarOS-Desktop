// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The parameters a stream offers, as PipeWire wants them.

use pipewire::spa;
use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use spa::param::video::VideoFormat;
use spa::param::ParamType;
use spa::pod::serialize::PodSerializer;
use spa::pod::{ChoiceValue, Object, Property, PropertyFlags, Value};
use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Id, Rectangle, SpaTypes};

/// Pictures per second at most, whatever the screen does.
const MAX_RATE: u32 = 144;

fn choice<T: spa::pod::CanonicalFixedSizedPod>(e: ChoiceEnum<T>) -> Choice<T> {
    Choice(ChoiceFlags::empty(), e)
}

fn bytes(object: Object) -> Option<Vec<u8>> {
    let cursor = std::io::Cursor::new(Vec::new());
    let (cursor, _) = PodSerializer::serialize(cursor, &Value::Object(object)).ok()?;
    Some(cursor.into_inner())
}

/// A format of the size `width` x `height`; with `modifiers` for GPU
/// buffers. Only one modifier means that the choice is made.
pub fn offer(width: u32, height: u32, modifiers: &[u64]) -> Option<Vec<u8>> {
    let mut properties = vec![
        Property::new(
            FormatProperties::MediaType.as_raw(),
            Value::Id(Id(MediaType::Video.as_raw())),
        ),
        Property::new(
            FormatProperties::MediaSubtype.as_raw(),
            Value::Id(Id(MediaSubtype::Raw.as_raw())),
        ),
        Property::new(
            FormatProperties::VideoFormat.as_raw(),
            Value::Id(Id(VideoFormat::BGRx.as_raw())),
        ),
    ];
    if let Some(first) = modifiers.first() {
        let value = if modifiers.len() == 1 {
            Value::Long(*first as i64)
        } else {
            Value::Choice(ChoiceValue::Long(choice(ChoiceEnum::Enum {
                default: *first as i64,
                alternatives: modifiers.iter().map(|m| *m as i64).collect(),
            })))
        };
        let mut flags = PropertyFlags::MANDATORY;
        if modifiers.len() > 1 {
            flags |= PropertyFlags::DONT_FIXATE;
        }
        properties.push(Property {
            key: FormatProperties::VideoModifier.as_raw(),
            flags,
            value,
        });
    }
    let rate = |num| Fraction { num, denom: 1 };
    properties.extend([
        Property::new(
            FormatProperties::VideoSize.as_raw(),
            Value::Rectangle(Rectangle { width, height }),
        ),
        // Zero: a picture comes when something changed.
        Property::new(
            FormatProperties::VideoFramerate.as_raw(),
            Value::Fraction(rate(0)),
        ),
        Property::new(
            FormatProperties::VideoMaxFramerate.as_raw(),
            Value::Choice(ChoiceValue::Fraction(choice(ChoiceEnum::Range {
                default: rate(60),
                min: rate(1),
                max: rate(MAX_RATE),
            }))),
        ),
    ]);
    bytes(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties,
    })
}

/// The buffers for an agreed format: one block each, as GPU buffers or
/// shared memory.
pub fn buffers(size: u32, stride: u32, gpu: bool) -> Option<Vec<u8>> {
    use spa::sys as s;
    let kind = if gpu {
        s::SPA_DATA_DmaBuf
    } else {
        s::SPA_DATA_MemFd
    };
    let int = |key, v: u32| Property::new(key, Value::Int(v as i32));
    bytes(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            Property::new(
                s::SPA_PARAM_BUFFERS_buffers,
                Value::Choice(ChoiceValue::Int(choice(ChoiceEnum::Range {
                    default: 4,
                    min: 2,
                    max: 8,
                }))),
            ),
            int(s::SPA_PARAM_BUFFERS_blocks, 1),
            int(s::SPA_PARAM_BUFFERS_size, size),
            int(s::SPA_PARAM_BUFFERS_stride, stride),
            Property::new(
                s::SPA_PARAM_BUFFERS_dataType,
                Value::Choice(ChoiceValue::Int(choice(ChoiceEnum::Flags {
                    default: 1 << kind,
                    flags: vec![1 << kind],
                }))),
            ),
        ],
    })
}

/// Room for the time of every picture.
pub fn header() -> Option<Vec<u8>> {
    use spa::sys as s;
    bytes(Object {
        type_: SpaTypes::ObjectParamMeta.as_raw(),
        id: ParamType::Meta.as_raw(),
        properties: vec![
            Property::new(s::SPA_PARAM_META_type, Value::Id(Id(s::SPA_META_Header))),
            Property::new(
                s::SPA_PARAM_META_size,
                Value::Int(std::mem::size_of::<s::spa_meta_header>() as i32),
            ),
        ],
    })
}

/// What the format that was agreed on says about GPU buffers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Agreed {
    Memory,
    Gpu(u64),
    /// Still several to choose from.
    Open(Vec<u64>),
}

pub fn agreed(value: &Value) -> Option<Agreed> {
    let Value::Object(o) = value else {
        return None;
    };
    let modifier = o
        .properties
        .iter()
        .find(|p| p.key == FormatProperties::VideoModifier.as_raw());
    Some(match modifier.map(|p| &p.value) {
        None => Agreed::Memory,
        Some(Value::Long(m)) => Agreed::Gpu(*m as u64),
        Some(Value::Choice(ChoiceValue::Long(Choice(_, e)))) => match e {
            ChoiceEnum::None(m) => Agreed::Gpu(*m as u64),
            ChoiceEnum::Enum {
                default,
                alternatives,
            } => {
                let mut list = vec![*default as u64];
                for m in alternatives {
                    if !list.contains(&(*m as u64)) {
                        list.push(*m as u64);
                    }
                }
                Agreed::Open(list)
            }
            _ => return None,
        },
        Some(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use spa::pod::deserialize::PodDeserializer;

    fn read(bytes: Option<Vec<u8>>) -> Value {
        let bytes = bytes.unwrap_or_else(|| panic!("not serialized"));
        PodDeserializer::deserialize_any_from(&bytes)
            .map(|(_, v)| v)
            .unwrap_or_else(|e| panic!("{e:?}"))
    }

    #[test]
    fn offers_say_which_buffers_they_mean() {
        assert_eq!(agreed(&read(offer(4, 2, &[]))), Some(Agreed::Memory));
        assert_eq!(agreed(&read(offer(4, 2, &[7]))), Some(Agreed::Gpu(7)));
        assert_eq!(
            agreed(&read(offer(4, 2, &[7, u64::MAX]))),
            Some(Agreed::Open(vec![7, u64::MAX]))
        );
        assert_eq!(agreed(&Value::None), None);
    }

    #[test]
    fn buffers_and_header_are_valid_objects() {
        assert!(matches!(read(buffers(32, 16, true)), Value::Object(_)));
        assert!(matches!(read(header()), Value::Object(_)));
    }
}
