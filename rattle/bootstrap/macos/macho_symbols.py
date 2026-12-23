"""Read the symbol table of a Mach-O program that the ARM64 backend wrote, and check that it is well formed."""
import struct

LC_SYMTAB, LC_DYSYMTAB, LC_SEGMENT_64, LC_CODE_SIGNATURE = 0x2, 0xB, 0x19, 0x1D
LOCAL_IN_SECTION = 0x0E


def require(condition, message):
    if not condition:
        raise SystemExit(f'symbol table: {message}')


def load_commands(data):
    magic, _, _, _, count, size, _, _ = struct.unpack_from('<8I', data)
    require(magic == 0xFEEDFACF, 'not a 64-bit Mach-O file')
    at, commands = 32, {}
    for _ in range(count):
        command, length = struct.unpack_from('<2I', data, at)
        commands.setdefault(command, []).append(data[at:at + length])
        at += length
    require(at == 32 + size, 'the load commands have another size than the header says')
    return commands


def text_section(commands):
    for segment in commands[LC_SEGMENT_64]:
        for at in range(72, len(segment), 80):
            if segment[at:at + 16].rstrip(b'\0') == b'__text':
                return struct.unpack_from('<2Q', segment, at + 32)
    raise SystemExit('symbol table: the program has no __text')


def symbols_of(path):
    """The (address, name) of every symbol, in the table's order."""
    data = path.read_bytes()
    commands = load_commands(data)
    start, size = text_section(commands)
    entries, count, names, names_size = struct.unpack_from('<4I', commands[LC_SYMTAB][0], 8)
    signature = struct.unpack_from('<I', commands[LC_CODE_SIGNATURE][0], 8)[0]
    require(entries % 8 == 0, 'the entries are not aligned')
    require(entries + 16 * count <= names and names + names_size <= signature, 'the parts overlap')
    require(struct.unpack_from('<6I', commands[LC_DYSYMTAB][0], 8) == (0, count, count, 0, count, 0),
            'not every symbol is counted as a local one')
    found = []
    for i in range(count):
        name, kind, section, extra, address = struct.unpack_from('<I2BHQ', data, entries + 16 * i)
        require((kind, section, extra) == (LOCAL_IN_SECTION, 1, 0), f'entry {i} is not a local symbol of __text')
        require(0 < name < names_size, f'entry {i} has no name')
        require(start <= address < start + size and address % 4 == 0, f'entry {i} is not at an instruction of __text')
        end = data.index(b'\0', names + name)
        require(end < names + names_size, f'the name of entry {i} has no end')
        found.append((address, data[names + name:end].decode()))
    require(found == sorted(found, key=lambda symbol: symbol[0]), 'the entries are not in the order of their addresses')
    require(len({address for address, _ in found}) == count, 'two entries have one address')
    require(not found or found[0][0] == start, 'the first code of __text has no name')
    return found
