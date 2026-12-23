//! Уровни доверия Windows в том виде, в каком их хранит система. Программа не может менять то, что выше её уровня.

/// Обычные программы на уровне 0x2000, вкладки браузера на 0x1000. Клетка между ними, и чужое с ней не спутать.
pub const CAGE: u32 = 0x1A00;

const HEAD: usize = 20;
const DACL: u16 = 0x0004;
const SACL: u16 = 0x0010;
const PROTECTED: u16 = 0x1000;
const REQUEST: u16 = 0x0100;
const INHERITS: u16 = 0x0400;
const WHOLE: u16 = 0x8000;
const ALLOW: u8 = 0;
const LABEL: u8 = 0x11;
const NO_WRITE_UP: u32 = 1;
const NO_READ_UP: u32 = 2;
const ORDINARY: u32 = 0x2000;
const TO_CHILDREN: u8 = 3;
const WRITE_OWNER: u32 = 0x0008_0000;

pub fn sid(level: u32) -> Vec<u8> {
    let mut sid = vec![1, 1, 0, 0, 0, 0, 0, 16];
    sid.extend(level.to_le_bytes());
    sid
}

fn entry(kind: u8, sid: &[u8], mask: u32) -> Vec<u8> {
    let mut out = vec![kind, 0];
    out.extend((8 + sid.len() as u16).to_le_bytes());
    out.extend(mask.to_le_bytes());
    out.extend(sid);
    out
}

/// Описание прав из одного списка: `at` — место его адреса в заголовке.
fn describe(control: u16, at: usize, entries: &[u8], count: usize) -> Vec<u8> {
    let mut out = vec![0; HEAD];
    out[0] = 1;
    out[2..4].copy_from_slice(&(WHOLE | control).to_le_bytes());
    out[at..at + 4].copy_from_slice(&(HEAD as u32).to_le_bytes());
    out.extend([2, 0]);
    out.extend((8 + entries.len() as u16).to_le_bytes());
    out.extend((count as u16).to_le_bytes());
    out.extend([0, 0]);
    out.extend(entries);
    out
}

/// Отметка уровня для предмета с правами `old`. Без уровня снимает отметку.
pub fn mark(level: Option<u32>, old: &[u8]) -> Vec<u8> {
    let entry = level.map(|level| entry(LABEL, &sid(level), NO_WRITE_UP)).unwrap_or_default();
    describe(beside(old), 12, &entry, usize::from(level.is_some()))
}

/// Отметка для папки приложения: из клетки её не видно, и новые файлы в ней тоже.
pub fn shut(old: &[u8]) -> Vec<u8> {
    let mut entry = entry(LABEL, &sid(ORDINARY), NO_WRITE_UP | NO_READ_UP);
    entry[1] = TO_CHILDREN;
    describe(beside(old), 12, &entry, 1)
}

/// Права для новых предметов: каждому перечисленному своё.
pub fn plain(allowed: &[(&[u8], u32)]) -> Vec<u8> {
    let entries: Vec<u8> = allowed.iter().flat_map(|(sid, mask)| entry(ALLOW, sid, *mask)).collect();
    describe(DACL, 16, &entries, allowed.len())
}

fn short(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?).into())
}

/// Список прав: сколько в нём записей и сами записи.
fn list(bytes: &[u8], at: usize) -> Option<(usize, &[u8])> {
    let at = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
    if at == 0 {
        return None;
    }
    Some((short(bytes, at + 4)?, bytes.get(at + 8..at + short(bytes, at + 2)?)?))
}

/// Уровень, отмеченный на файле. Без отметки файл обычный.
pub fn level(rights: &[u8]) -> Option<u32> {
    let (count, mut rest) = list(rights, 12)?;
    for _ in 0..count {
        let size = short(rest, 2)?.max(4);
        let entry = rest.get(..size)?;
        if entry[0] == LABEL {
            return Some(u32::from_le_bytes(entry.get(16..20)?.try_into().ok()?));
        }
        rest = &rest[size..];
    }
    None
}

/// Те же права и ещё право ставить отметку. На дисках для данных у хозяина файла его обычно нет.
pub fn lend(rights: &[u8], user: &[u8]) -> Option<Vec<u8>> {
    let (count, entries) = list(rights, 16)?;
    let mut all = entry(ALLOW, user, WRITE_OWNER);
    all.extend(entries);
    Some(describe(kept(rights)?, 16, &all, count + 1))
}

/// Прежние права для возврата на место: без просьбы Windows забыла бы, что они пришли от папки выше.
pub fn restore(rights: &[u8]) -> Option<Vec<u8>> {
    let (count, entries) = list(rights, 16)?;
    Some(describe(kept(rights)?, 16, entries, count))
}

fn kept(rights: &[u8]) -> Option<u16> {
    Some(DACL | noted(short(rights, 2)? as u16))
}

/// То же для списка с отметкой: его признаки стоят на один разряд выше.
fn beside(rights: &[u8]) -> u16 {
    let control = short(rights, 2).unwrap_or_default() as u16;
    SACL | (noted(control >> 1) << 1)
}

/// Признаки наследования. Без просьбы Windows их не сохраняет, и права потом выглядят чужими.
fn noted(control: u16) -> u16 {
    let keep = control & (PROTECTED | INHERITS);
    keep | if keep & INHERITS != 0 { REQUEST } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_is_written_and_read_back() {
        assert_eq!(level(&mark(Some(CAGE), &[])), Some(CAGE));
        assert_eq!(level(&mark(None, &[])), None);
        assert_eq!(level(&[1, 0, 4]), None);
        assert_eq!(mark(Some(CAGE), &[]).len(), 48);
        let control = |old: [u8; 4]| short(&mark(None, &old), 2).unwrap();
        assert_eq!((control([1, 0, 0x04, 0x88]), control([1, 0, 0x04, 0x84])), (0x8A10, 0x8010));
    }

    #[test]
    fn lent_rights_return_as_they_were() {
        let user = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
        let mut before = plain(&[(&user, 0x0013_01BF), (&sid(7), 1)]);
        before[3] |= (INHERITS >> 8) as u8;
        let lent = lend(&before, &user).unwrap();
        assert_eq!(list(&lent, 16).unwrap().0, 3);
        assert_eq!(&lent[lent.len() - 40..], &before[before.len() - 40..]);
        let mut back = restore(&before).unwrap();
        assert_eq!(short(&back, 2).unwrap() as u16 & REQUEST, REQUEST);
        back[3] &= !(REQUEST >> 8) as u8;
        assert_eq!(back, before);
    }
}
