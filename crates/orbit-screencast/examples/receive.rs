// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Receives a stream and describes its pictures, like a program that
//! records: `receive <node> <pictures> [gpu]`.

use std::cell::Cell;
use std::rc::Rc;

use pipewire as pw;
use pw::spa;
use spa::param::format::FormatProperties as F;
use spa::pod::{ChoiceValue, Object, Property, PropertyFlags, Value};
use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Id};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let node: u32 = args.first().ok_or("node missing")?.parse()?;
    let wanted: u32 = args.get(1).ok_or("number missing")?.parse()?;
    let gpu = args.get(2).is_some_and(|a| a == "gpu");
    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main, None)?;
    let core = context.connect_rc(None)?;
    let stream = pw::stream::StreamBox::new(
        &core,
        "receive",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )?;
    let quit = Rc::new(Cell::new(false));
    let done = Rc::clone(&quit);
    let start = std::time::Instant::now();
    let _listener = stream
        .add_local_listener_with_user_data((0u32, spa::param::video::VideoInfoRaw::new()))
        .state_changed(|_, _, _, new| eprintln!("state {new:?}"))
        .param_changed(|_, (_, info), id, param| {
            if let Some(p) = param.filter(|_| id == spa::param::ParamType::Format.as_raw()) {
                let _ = info.parse(p);
                println!(
                    "format {}x{} modifier {:#x}",
                    info.size().width,
                    info.size().height,
                    info.modifier()
                );
            }
        })
        .process(move |stream, (count, info)| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let size = data.chunk().size();
            let (w, h) = (info.size().width, info.size().height);
            let at = ((h / 2) * data.chunk().stride() as u32 + w / 4 * 4) as usize;
            let kind = data.type_();
            let pixel = data
                .data()
                .and_then(|d| d.get(at..at + 4))
                .map(<[u8]>::to_vec);
            *count += 1;
            println!(
                "{count} after {} ms: {size} bytes, {kind:?}, {pixel:?}",
                start.elapsed().as_millis()
            );
            if *count >= wanted {
                done.set(true);
            }
        })
        .register()?;
    let mut properties = vec![
        Property::new(
            F::MediaType.as_raw(),
            Value::Id(Id(spa::param::format::MediaType::Video.as_raw())),
        ),
        Property::new(
            F::MediaSubtype.as_raw(),
            Value::Id(Id(spa::param::format::MediaSubtype::Raw.as_raw())),
        ),
        Property::new(
            F::VideoFormat.as_raw(),
            Value::Id(Id(spa::param::video::VideoFormat::BGRx.as_raw())),
        ),
    ];
    if gpu {
        // Linear and the Y and X tiling of Intel, as a decoder would name.
        properties.push(Property {
            key: F::VideoModifier.as_raw(),
            flags: PropertyFlags::MANDATORY | PropertyFlags::DONT_FIXATE,
            value: Value::Choice(ChoiceValue::Long(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Enum {
                    default: 0,
                    alternatives: vec![0, 0x0100_0000_0000_0001, 0x0100_0000_0000_0002],
                },
            ))),
        });
    }
    let (cursor, _) = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties,
        }),
    )
    .map_err(|e| format!("{e:?}"))?;
    let bytes = cursor.into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&bytes).ok_or("format")?];
    stream.connect(
        spa::utils::Direction::Input,
        Some(node),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    while !quit.get() {
        main.loop_().iterate(pw::loop_::Timeout::Infinite);
    }
    Ok(())
}
