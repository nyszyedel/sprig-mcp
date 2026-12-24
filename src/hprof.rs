use std::{
    collections::HashMap,
    io::{self, Read},
};

use anyhow::{Context, Result, bail};

const OBJECT_HEADER: u64 = 12;
const ARRAY_HEADER: u64 = 16;
const REFERENCE: u64 = 4;
/// Keeps a damaged dump with a class that is its own ancestor from running forever.
const MAX_ANCESTORS: usize = 1000;
const PRIMITIVES: [(&str, u64); 8] = [
    ("boolean[]", 1),
    ("char[]", 2),
    ("float[]", 4),
    ("double[]", 8),
    ("byte[]", 1),
    ("short[]", 2),
    ("int[]", 4),
    ("long[]", 8),
];

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Usage {
    pub objects: u64,
    pub bytes: u64,
}

#[derive(Default)]
struct Class {
    parent: u64,
    fields: u64,
}

/// Number and size of the objects of each class in a heap dump. Reads the HPROF format as a stream and keeps no object contents.
///
/// HPROF does not contain the real object sizes, so they are calculated for a 64-bit JVM with compressed references.
pub fn histogram(input: impl Read) -> Result<HashMap<String, Usage>> {
    let mut dump = Dump::new(input)?;
    while let Some(tag) = dump.next_tag()? {
        dump.u32()?;
        let length = u64::from(dump.u32()?);
        dump.record(tag, length)
            .context("the heap dump is incomplete or damaged")?;
    }
    Ok(dump.usages())
}

struct Dump<R> {
    input: R,
    id_size: u64,
    /// Bytes read since the current heap dump segment started.
    position: u64,
    strings: HashMap<u64, String>,
    names: HashMap<u64, u64>,
    classes: HashMap<u64, Class>,
    instances: HashMap<u64, u64>,
    arrays: HashMap<u64, Usage>,
    primitive_arrays: [Usage; 8],
}

impl<R: Read> Dump<R> {
    fn new(mut input: R) -> Result<Self> {
        let mut magic = [0; 19];
        input
            .read_exact(&mut magic)
            .context("the heap dump is empty")?;
        if !magic.starts_with(b"JAVA PROFILE 1.0.") {
            bail!("the heap dump is not in HPROF format, only HotSpot JVMs write it");
        }
        let mut dump = Self {
            input,
            id_size: 0,
            position: 0,
            strings: HashMap::new(),
            names: HashMap::new(),
            classes: HashMap::new(),
            instances: HashMap::new(),
            arrays: HashMap::new(),
            primitive_arrays: Default::default(),
        };
        dump.id_size = u64::from(dump.u32()?);
        if dump.id_size != 4 && dump.id_size != 8 {
            bail!("the heap dump has an unknown identifier size");
        }
        dump.skip(8)?;
        Ok(dump)
    }

    fn next_tag(&mut self) -> Result<Option<u8>> {
        let mut tag = [0];
        match self.input.read_exact(&mut tag) {
            Ok(()) => Ok(Some(tag[0])),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn record(&mut self, tag: u8, length: u64) -> Result<()> {
        match tag {
            0x01 => {
                let id = self.id()?;
                let length = length
                    .checked_sub(self.id_size)
                    .context("invalid string length")?;
                let mut text = Vec::new();
                self.input.by_ref().take(length).read_to_end(&mut text)?;
                self.strings
                    .insert(id, String::from_utf8_lossy(&text).into_owned());
            }
            0x02 => {
                self.skip(4)?;
                let class = self.id()?;
                self.skip(4)?;
                let name = self.id()?;
                self.names.insert(class, name);
            }
            0x0C | 0x1C => {
                self.position = 0;
                while self.position < length {
                    self.object()?;
                }
            }
            _ => self.skip(length)?,
        }
        Ok(())
    }

    fn object(&mut self) -> Result<()> {
        let id = self.id_size;
        match self.u8()? {
            0xFF | 0x05 | 0x07 => self.skip(id)?,
            0x01 => self.skip(2 * id)?,
            0x02 | 0x03 | 0x08 => self.skip(id + 8)?,
            0x04 | 0x06 => self.skip(id + 4)?,
            0x20 => self.class()?,
            0x21 => {
                self.skip(id + 4)?;
                let class = self.id()?;
                let length = u64::from(self.u32()?);
                self.skip(length)?;
                *self.instances.entry(class).or_default() += 1;
            }
            0x22 => {
                self.skip(id + 4)?;
                let length = u64::from(self.u32()?);
                let class = self.id()?;
                self.skip(length * id)?;
                add_array(self.arrays.entry(class).or_default(), length * REFERENCE);
            }
            0x23 => {
                self.skip(id + 4)?;
                let length = u64::from(self.u32()?);
                let kind = self.u8()?;
                let index = usize::from(kind.wrapping_sub(4));
                let (_, size) = PRIMITIVES.get(index).context("unknown array type")?;
                self.skip(length * size)?;
                add_array(&mut self.primitive_arrays[index], length * size);
            }
            tag => bail!("unknown heap dump tag {tag:#x}"),
        }
        Ok(())
    }

    fn class(&mut self) -> Result<()> {
        let class = self.id()?;
        self.skip(4)?;
        let parent = self.id()?;
        self.skip(5 * self.id_size + 4)?;
        for _ in 0..self.u16()? {
            self.skip(2)?;
            self.value()?;
        }
        for _ in 0..self.u16()? {
            self.skip(self.id_size)?;
            self.value()?;
        }
        let mut fields = 0;
        for _ in 0..self.u16()? {
            self.skip(self.id_size)?;
            fields += match self.u8()? {
                2 => REFERENCE,
                kind => primitive_size(kind)?,
            };
        }
        self.classes.insert(class, Class { parent, fields });
        Ok(())
    }

    fn value(&mut self) -> Result<()> {
        let size = match self.u8()? {
            2 => self.id_size,
            kind => primitive_size(kind)?,
        };
        self.skip(size)
    }

    fn usages(&self) -> HashMap<String, Usage> {
        let mut usages: HashMap<String, Usage> = HashMap::new();
        let mut add = |name: String, usage: Usage| {
            let total = usages.entry(name).or_default();
            total.objects += usage.objects;
            total.bytes += usage.bytes;
        };
        for (class, &objects) in &self.instances {
            let bytes = objects * self.instance_size(*class);
            add(self.class_name(*class), Usage { objects, bytes });
        }
        for (class, usage) in &self.arrays {
            add(self.class_name(*class), *usage);
        }
        for ((name, _), usage) in PRIMITIVES.iter().zip(self.primitive_arrays) {
            if usage.objects > 0 {
                add((*name).to_owned(), usage);
            }
        }
        usages
    }

    fn instance_size(&self, class: u64) -> u64 {
        let mut fields = 0;
        let mut current = self.classes.get(&class);
        for _ in 0..MAX_ANCESTORS {
            let Some(class) = current else { break };
            fields += class.fields;
            current = self.classes.get(&class.parent);
        }
        align(OBJECT_HEADER + fields)
    }

    fn class_name(&self, class: u64) -> String {
        self.names
            .get(&class)
            .and_then(|name| self.strings.get(name))
            .map_or_else(|| "unknown class".to_owned(), |name| readable(name))
    }

    fn skip(&mut self, bytes: u64) -> Result<()> {
        let skipped = io::copy(&mut self.input.by_ref().take(bytes), &mut io::sink())?;
        if skipped < bytes {
            bail!("unexpected end");
        }
        self.position += bytes;
        Ok(())
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.input.read_exact(&mut bytes)?;
        self.position += N as u64;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8> {
        self.bytes().map(u8::from_be_bytes)
    }

    fn u16(&mut self) -> Result<u16> {
        self.bytes().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        self.bytes().map(u32::from_be_bytes)
    }

    fn id(&mut self) -> Result<u64> {
        if self.id_size == 4 {
            self.u32().map(u64::from)
        } else {
            self.bytes().map(u64::from_be_bytes)
        }
    }
}

fn add_array(usage: &mut Usage, content: u64) {
    usage.objects += 1;
    usage.bytes += align(ARRAY_HEADER + content);
}

fn primitive_size(kind: u8) -> Result<u64> {
    PRIMITIVES
        .get(usize::from(kind.wrapping_sub(4)))
        .map(|(_, size)| *size)
        .context("unknown field type")
}

fn align(bytes: u64) -> u64 {
    bytes.next_multiple_of(8)
}

/// Turns java/lang/String into java.lang.String and [[Ljava/lang/String; into java.lang.String[][].
fn readable(name: &str) -> String {
    let element = name.trim_start_matches('[');
    let dimensions = name.len() - element.len();
    let element = match element {
        _ if dimensions == 0 => element,
        "Z" => "boolean",
        "C" => "char",
        "F" => "float",
        "D" => "double",
        "B" => "byte",
        "S" => "short",
        "I" => "int",
        "J" => "long",
        _ => element.trim_start_matches('L').trim_end_matches(';'),
    };
    format!("{}{}", element.replace('/', "."), "[]".repeat(dimensions))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn record(tag: u8, body: &[u8]) -> Vec<u8> {
        let length = u32::try_from(body.len()).unwrap();
        [&[tag], &[0; 4][..], &length.to_be_bytes(), body].concat()
    }

    fn id(value: u64) -> [u8; 8] {
        value.to_be_bytes()
    }

    fn class(class: u64, name: &str) -> Vec<u8> {
        let string = record(0x01, &[&id(class + 100)[..], name.as_bytes()].concat());
        let load = [&[0; 4][..], &id(class), &[0; 4], &id(class + 100)].concat();
        [string, record(0x02, &load)].concat()
    }

    fn class_dump(class: u64, parent: u64, fields: &[u8]) -> Vec<u8> {
        let mut dump = [&[0x20][..], &id(class), &[0; 4], &id(parent), &[0; 44]].concat();
        dump.extend([0, 1, 0, 7, 10, 0, 0, 0, 1]);
        dump.extend([&[0, 1][..], &id(1), &[2], &id(2)].concat());
        dump.extend(u16::try_from(fields.len()).unwrap().to_be_bytes());
        for field in fields {
            dump.extend([&id(3)[..], &[*field]].concat());
        }
        dump
    }

    fn instance(class: u64) -> Vec<u8> {
        [
            &[0x21][..],
            &id(9),
            &[0; 4],
            &id(class),
            &[0, 0, 0, 3],
            b"abc",
        ]
        .concat()
    }

    /// Two orders with an inherited long and an own reference, an array of two orders and ten bytes.
    pub fn dump() -> Vec<u8> {
        let roots = [
            &[0xFF][..],
            &id(9),
            &[0x01],
            &id(9),
            &id(9),
            &[0x03],
            &id(9),
            &[0; 8],
            &[0x06],
            &id(9),
            &[0; 4],
        ]
        .concat();
        let orders = [
            &[0x22][..],
            &id(9),
            &[0; 4],
            &[0, 0, 0, 2],
            &id(12),
            &id(9),
            &id(9),
        ]
        .concat();
        let bytes = [&[0x23][..], &id(9), &[0; 4], &[0, 0, 0, 10, 8], &[0; 10]].concat();
        let segment = [
            roots,
            class_dump(10, 0, &[11]),
            class_dump(11, 10, &[2]),
            instance(11),
            instance(11),
            orders,
            bytes,
        ]
        .concat();
        [
            b"JAVA PROFILE 1.0.2\0".to_vec(),
            vec![0, 0, 0, 8],
            vec![0; 8],
            class(10, "demo/Entity"),
            class(11, "demo/Order"),
            class(12, "[Ldemo/Order;"),
            record(0x05, &[0; 12]),
            record(0x1C, &segment),
            record(0x2C, &[]),
        ]
        .concat()
    }

    #[test]
    fn counts_objects_and_calculates_their_size() {
        let usages = histogram(dump().as_slice()).unwrap();
        let expected = [
            ("demo.Order", 2, 2 * 24),
            ("demo.Order[]", 1, 24),
            ("byte[]", 1, 32),
        ];
        assert_eq!(usages.len(), expected.len());
        for (name, objects, bytes) in expected {
            assert_eq!(usages[name], Usage { objects, bytes }, "{name}");
        }
    }

    #[test]
    fn rejects_other_formats_and_incomplete_dumps() {
        assert!(
            histogram(&b"<html>not a heap dump</html>"[..])
                .unwrap_err()
                .to_string()
                .contains("not in HPROF format")
        );
        let dump = dump();
        assert!(
            histogram(&dump[..dump.len() - 20])
                .unwrap_err()
                .to_string()
                .contains("incomplete")
        );
    }

    #[test]
    fn makes_class_names_readable() {
        assert_eq!(readable("java/util/Map$Entry"), "java.util.Map$Entry");
        assert_eq!(readable("[[Ljava/lang/String;"), "java.lang.String[][]");
        assert_eq!(readable("[[I"), "int[][]");
    }

    #[test]
    fn survives_a_class_that_extends_itself() {
        let segment = [class_dump(10, 10, &[]), instance(10)].concat();
        let dump = [
            b"JAVA PROFILE 1.0.2\0".to_vec(),
            vec![0, 0, 0, 8],
            vec![0; 8],
            class(10, "demo/Loop"),
            record(0x1C, &segment),
        ]
        .concat();
        assert_eq!(histogram(dump.as_slice()).unwrap()["demo.Loop"].objects, 1);
    }
}
