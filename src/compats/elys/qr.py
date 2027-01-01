# Elys qr surface: real QR encoder (byte mode, versions 1-10,
# all EC levels) with the upstream elys.qr API shape. Upstream
# vendors the python-qrcode library; modules only ever see
# QRCode/add_data/make/get_matrix/print_ascii, so this is a
# from-scratch encoder with the same names/constants, not a
# copy of the vendored code.

import bisect as _bisect
import typing as _typing

ERROR_CORRECT_L = 1
ERROR_CORRECT_M = 0
ERROR_CORRECT_Q = 3
ERROR_CORRECT_H = 2

MODE_NUMBER = 1
MODE_ALPHA_NUM = 2
MODE_8BIT_BYTE = 4
MODE_KANJI = 8

MODE_SIZE_SMALL = 0
MODE_SIZE_MEDIUM = 1
MODE_SIZE_LARGE = 2

PAD0 = 0xEC
PAD1 = 0x11

G15 = (1 << 10) | 0x537
G15_MASK = (1 << 14) | 0x77C4
G18 = (1 << 12) | 0xF25
BCH_type_number = G18
BCH_type_info = G15

ALPHA_NUM = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:"
RE_ALPHA_NUM = re.compile(
    b"^[" + re.escape(ALPHA_NUM) + rb"]*$")

# (ec codewords per block, ((blocks, data cw per block), ...))
# per version 1..10, keyed by EC level constant.
_QR_EC_TABLE = {
    1: {ERROR_CORRECT_L: (7, ((1, 19),)),
        ERROR_CORRECT_M: (10, ((1, 16),)),
        ERROR_CORRECT_Q: (13, ((1, 13),)),
        ERROR_CORRECT_H: (17, ((1, 9),))},
    2: {ERROR_CORRECT_L: (10, ((1, 34),)),
        ERROR_CORRECT_M: (16, ((1, 28),)),
        ERROR_CORRECT_Q: (22, ((1, 22),)),
        ERROR_CORRECT_H: (28, ((1, 16),))},
    3: {ERROR_CORRECT_L: (15, ((1, 55),)),
        ERROR_CORRECT_M: (26, ((1, 44),)),
        ERROR_CORRECT_Q: (18, ((2, 17),)),
        ERROR_CORRECT_H: (22, ((2, 13),))},
    4: {ERROR_CORRECT_L: (20, ((1, 80),)),
        ERROR_CORRECT_M: (18, ((2, 32),)),
        ERROR_CORRECT_Q: (26, ((2, 24),)),
        ERROR_CORRECT_H: (16, ((4, 9),))},
    5: {ERROR_CORRECT_L: (26, ((1, 108),)),
        ERROR_CORRECT_M: (24, ((2, 43),)),
        ERROR_CORRECT_Q: (18, ((2, 15), (2, 16))),
        ERROR_CORRECT_H: (22, ((2, 11), (2, 12)))},
    6: {ERROR_CORRECT_L: (18, ((2, 68),)),
        ERROR_CORRECT_M: (16, ((4, 27),)),
        ERROR_CORRECT_Q: (24, ((4, 19),)),
        ERROR_CORRECT_H: (28, ((4, 15),))},
    7: {ERROR_CORRECT_L: (20, ((2, 78),)),
        ERROR_CORRECT_M: (18, ((4, 31),)),
        ERROR_CORRECT_Q: (18, ((2, 14), (4, 15))),
        ERROR_CORRECT_H: (26, ((4, 13), (1, 14)))},
    8: {ERROR_CORRECT_L: (24, ((2, 97),)),
        ERROR_CORRECT_M: (22, ((2, 38), (2, 39))),
        ERROR_CORRECT_Q: (22, ((4, 18), (2, 19))),
        ERROR_CORRECT_H: (26, ((4, 14), (2, 15)))},
    9: {ERROR_CORRECT_L: (30, ((2, 116),)),
        ERROR_CORRECT_M: (22, ((3, 36), (2, 37))),
        ERROR_CORRECT_Q: (20, ((4, 16), (4, 17))),
        ERROR_CORRECT_H: (24, ((4, 12), (4, 13)))},
    10: {ERROR_CORRECT_L: (18, ((2, 68), (2, 69))),
         ERROR_CORRECT_M: (26, ((4, 43), (1, 44))),
         ERROR_CORRECT_Q: (24, ((6, 19), (2, 20))),
         ERROR_CORRECT_H: (28, ((6, 15), (2, 16)))},
}
_QR_ALIGN = {
    1: (), 2: (6, 18), 3: (6, 22), 4: (6, 26), 5: (6, 30),
    6: (6, 34), 7: (6, 22, 38), 8: (6, 24, 42),
    9: (6, 26, 46), 10: (6, 28, 50),
}
_QR_REMAINDER = {1: 0, 2: 7, 3: 7, 4: 7, 5: 7, 6: 7,
                 7: 0, 8: 0, 9: 0, 10: 0}
_QR_VERSION_INFO = {7: 0x07C94, 8: 0x085BC, 9: 0x09A99,
                    10: 0x0A4D3}
PATTERN_POSITION_TABLE = [_QR_ALIGN[v] for v in range(1, 11)]
RS_BLOCK_TABLE = _QR_EC_TABLE
RS_BLOCK_OFFSET = 0
BIT_LIMIT_TABLE = {
    MODE_NUMBER: (10, 12, 14), MODE_ALPHA_NUM: (9, 11, 13),
    MODE_8BIT_BYTE: (8, 16, 16), MODE_KANJI: (8, 10, 12),
}
NUMBER_LENGTH = BIT_LIMIT_TABLE

# GF(256) tables, primitive polynomial x^8+x^4+x^3+x^2+1.
EXP_TABLE = [0] * 512
LOG_TABLE = [0] * 256
_x = 1
for _i in range(255):
    EXP_TABLE[_i] = _x
    LOG_TABLE[_x] = _i
    _x <<= 1
    if _x & 0x100:
        _x ^= 0x11D
for _i in range(255, 512):
    EXP_TABLE[_i] = EXP_TABLE[_i - 255]
del _x, _i


def BCH_digit(data):
    digit = 0
    while data != 0:
        digit += 1
        data >>= 1
    return digit


def glog(n):
    if n < 1:
        raise ValueError("glog(%d)" % n)
    return LOG_TABLE[n]


def gexp(n):
    while n < 0:
        n += 255
    while n >= 256:
        n -= 255
    return EXP_TABLE[n]


class Polynomial:
    def __init__(self, num, shift=0):
        if not num:
            raise ValueError("Polynomial is empty")
        offset = 0
        while offset < len(num) and num[offset] == 0:
            offset += 1
        self.num = list(num[offset:]) + [0] * shift

    def __getitem__(self, index):
        return self.num[index]

    def __len__(self):
        return len(self.num)

    def __mul__(self, other):
        result = [0] * (len(self) + len(other) - 1)
        for i in range(len(self)):
            for j in range(len(other)):
                result[i + j] ^= gexp(glog(self[i]) + glog(other[j]))
        return Polynomial(result)

    def __mod__(self, other):
        if len(self) - len(other) < 0:
            return self
        ratio = glog(self[0]) - glog(other[0])
        num = [self[i] ^ gexp(glog(other[i]) + ratio)
               if i < len(other) else self[i]
               for i in range(len(self))]
        return Polynomial(num) % other


rsPoly_LUT = {}


def _rs_generator(degree):
    if degree not in rsPoly_LUT:
        poly = Polynomial([1])
        for i in range(degree):
            poly = poly * Polynomial([1, gexp(i)])
        rsPoly_LUT[degree] = poly
    return rsPoly_LUT[degree]


class RSBlock:
    def __init__(self, total_count, data_count):
        self.total_count = total_count
        self.data_count = data_count

    def __repr__(self):
        return "RSBlock(%d, %d)" % (self.total_count,
                                    self.data_count)


def rs_blocks(version, error_correction):
    ec, groups = _QR_EC_TABLE[version][error_correction]
    blocks = []
    for count, data_cw in groups:
        blocks += [RSBlock(data_cw + ec, data_cw)] * count
    return blocks


class BitBuffer:
    def __init__(self):
        self.buffer = []
        self.length = 0

    def get(self, index):
        return ((self.buffer[index // 8] >> (7 - index % 8)) & 1) == 1

    def put(self, num, length):
        for i in range(length):
            self.put_bit(((num >> (length - i - 1)) & 1) == 1)

    def put_bit(self, bit):
        if self.length % 8 == 0:
            self.buffer.append(0)
        if bit:
            self.buffer[self.length // 8] |= 0x80 >> (self.length % 8)
        self.length += 1

    def __len__(self):
        return self.length

    def __repr__(self):
        return repr(self.buffer)


def mode_sizes_for_version(version):
    if version < 10:
        return MODE_SIZE_SMALL
    if version < 27:
        return MODE_SIZE_MEDIUM
    return MODE_SIZE_LARGE


def length_in_bits(mode, version):
    return BIT_LIMIT_TABLE[mode][mode_sizes_for_version(version)]


def check_version(version):
    if version is not None and not 1 <= version <= 40:
        raise ValueError("Invalid version (was %s, expected 1 to 40)"
                         % version)


def to_bytestring(data):
    if isinstance(data, bytes):
        return data
    return str(data).encode("utf-8")


def optimal_mode(data):
    data = to_bytestring(data)
    if data.isdigit():
        return MODE_NUMBER
    if RE_ALPHA_NUM.match(data):
        return MODE_ALPHA_NUM
    return MODE_8BIT_BYTE


class QRData:
    def __init__(self, data, mode=None, check_data=True):
        self.mode = mode or optimal_mode(data)
        if check_data and self.mode == MODE_8BIT_BYTE:
            self.data = to_bytestring(data)
        elif isinstance(data, bytes):
            self.data = data
        else:
            self.data = str(data).encode("utf-8")

    def __len__(self):
        return len(self.data)

    def write(self, buffer):
        data = self.data
        if self.mode == MODE_NUMBER:
            for i in range(0, len(data), 3):
                chunk = data[i:i + 3]
                buffer.put(int(chunk), {1: 4, 2: 7, 3: 10}[len(chunk)])
        elif self.mode == MODE_ALPHA_NUM:
            table = {c: i for i, c in enumerate(ALPHA_NUM)}
            for i in range(0, len(data) - 1, 2):
                buffer.put(table[data[i]] * 45 + table[data[i + 1]], 11)
            if len(data) % 2:
                buffer.put(table[data[-1]], 6)
        elif self.mode == MODE_8BIT_BYTE:
            for byte in data:
                buffer.put(byte, 8)
        else:
            raise NotImplementedError(
                "elys.qr: kanji mode is not implemented in RCUB "
                "compat (byte/alpha/numeric are)")

    def __repr__(self):
        return "QRData(%r)" % (self.data,)


def optimal_data_chunks(data, minimum=4):
    yield QRData(data)


def _qr_data_capacity(version, error_correction):
    _ec, groups = _QR_EC_TABLE[version][error_correction]
    return sum(count * cw for count, cw in groups)


def create_data(version, error_correction, data_list):
    buffer = BitBuffer()
    for data in data_list:
        buffer.put(data.mode, 4)
        buffer.put(len(data), length_in_bits(data.mode, version))
        data.write(buffer)
    capacity_bits = _qr_data_capacity(version, error_correction) * 8
    if len(buffer) > capacity_bits:
        raise DataOverflowError(
            "Code length overflow. Data size (%d) > size available "
            "(%d)" % (len(buffer), capacity_bits))
    buffer.put(0, min(4, capacity_bits - len(buffer)))
    while len(buffer) % 8:
        buffer.put_bit(False)
    pads = (PAD0, PAD1)
    index = 0
    while len(buffer) < capacity_bits:
        buffer.put(pads[index % 2], 8)
        index += 1
    return _qr_interleave(buffer.buffer, version, error_correction)


def _qr_interleave(data, version, error_correction):
    ec, groups = _QR_EC_TABLE[version][error_correction]
    blocks = []
    offset = 0
    for count, data_cw in groups:
        for _ in range(count):
            chunk = data[offset:offset + data_cw]
            offset += data_cw
            remainder = (Polynomial(chunk, ec)
                         % _rs_generator(ec)).num
            remainder = [0] * (ec - len(remainder)) + remainder
            blocks.append((chunk, remainder))
    result = []
    for i in range(max(len(b[0]) for b in blocks)):
        for chunk, _rem in blocks:
            if i < len(chunk):
                result.append(chunk[i])
    for i in range(ec):
        for _chunk, remainder in blocks:
            result.append(remainder[i])
    return result


def create_bytes(buffer, rs_blocks_):
    # Upstream helper shape: interleave pre-split blocks.
    result = []
    for i in range(max(len(b) for b in buffer)):
        for block in buffer:
            if i < len(block):
                result.append(block[i])
    return result


def copy_2d_array(source):
    return [list(row) for row in source]


def pattern_position(version):
    return list(_QR_ALIGN[version])


def precomputed_qr_blanks(version):
    return None


def mask_func(mask_pattern):
    return [
        lambda i, j: (i + j) % 2 == 0,
        lambda i, j: i % 2 == 0,
        lambda i, j: j % 3 == 0,
        lambda i, j: (i + j) % 3 == 0,
        lambda i, j: (i // 2 + j // 3) % 2 == 0,
        lambda i, j: (i * j) % 2 + (i * j) % 3 == 0,
        lambda i, j: ((i * j) % 2 + (i * j) % 3) % 2 == 0,
        lambda i, j: ((i * j) % 3 + (i + j) % 2) % 2 == 0,
    ][mask_pattern]


def lost_point(modules):
    # Penalty score (upstream name); simplified N1-N4 evaluation.
    size = len(modules)
    score = 0
    for row in modules:
        run = 1
        for i in range(1, size):
            if row[i] == row[i - 1]:
                run += 1
            else:
                if run >= 5:
                    score += run - 2
                run = 1
        if run >= 5:
            score += run - 2
    dark = sum(sum(1 for cell in row if cell) for row in modules)
    ratio = abs(dark * 100 // (size * size) - 50) // 5
    return score + ratio * 10


class DataOverflowError(Exception):
    pass


ModulesType = list


class ActiveWithNeighbors:
    """Upstream cell wrapper for print_tty rendering."""

    def __init__(self, modules, row, col):
        self.modules = modules
        self.row = row
        self.col = col

    def __bool__(self):
        return bool(self.modules[self.row][self.col])

    @property
    def active(self):
        return bool(self)

    def neighbors(self):
        size = len(self.modules)
        return [
            bool(self.modules[r][c])
            for r, c in ((self.row - 1, self.col),
                         (self.row + 1, self.col),
                         (self.row, self.col - 1),
                         (self.row, self.col + 1))
            if 0 <= r < size and 0 <= c < size
        ]


class QRCode:
    def __init__(self, version=None,
                 error_correction=ERROR_CORRECT_M,
                 box_size=10, border=4):
        check_version(version)
        if version is not None and version > 10:
            raise NotImplementedError(
                "elys.qr: versions above 10 are not implemented "
                "in RCUB compat")
        self._version = version
        self.error_correction = int(error_correction)
        self.box_size = int(box_size)
        self.border = int(border)
        self.clear()
        self._mask_pattern = None

    @property
    def version(self):
        if self._version is None:
            self.best_fit()
        return self._version

    @version.setter
    def version(self, value):
        check_version(value)
        if value is not None and value > 10:
            raise NotImplementedError(
                "elys.qr: versions above 10 are not implemented "
                "in RCUB compat")
        self._version = value

    @property
    def mask_pattern(self):
        return self._mask_pattern

    @mask_pattern.setter
    def mask_pattern(self, value):
        self._mask_pattern = value

    def clear(self):
        self.modules = None
        self.modules_count = 0
        self.data_cache = None
        self.data_list = []

    def add_data(self, data, optimize=20):
        if not isinstance(data, QRData):
            data = QRData(data)
        self.data_list.append(data)
        self.data_cache = None

    def best_fit(self, start=None):
        version = start or 1
        while version <= 10:
            buffer = BitBuffer()
            for data in self.data_list:
                buffer.put(data.mode, 4)
                buffer.put(len(data),
                           length_in_bits(data.mode, version))
                data.write(buffer)
            if len(buffer) <= _qr_data_capacity(
                    version, self.error_correction) * 8:
                self._version = version
                return version
            version += 1
        raise DataOverflowError(
            "Data does not fit in QR versions 1-10 at this EC "
            "level (RCUB compat limit)")

    def best_mask_pattern(self):
        best, best_score = 0, None
        for mask in range(8):
            self.makeImpl(False, mask)
            score = lost_point(self.modules)
            if best_score is None or score < best_score:
                best, best_score = mask, score
        return best

    def make(self, fit=True):
        if fit:
            self.best_fit(start=self._version)
        if self._mask_pattern is None:
            self._mask_pattern = self.best_mask_pattern()
        self.makeImpl(False, self._mask_pattern)

    def is_constrained(self, row, col):
        return self._reserved[row][col]

    def makeImpl(self, test, mask_pattern):
        version = self.version
        size = version * 4 + 17
        self.modules_count = size
        self.modules = [[None] * size for _ in range(size)]
        self._reserved = [[False] * size for _ in range(size)]
        self.setup_position_probe_pattern(0, 0)
        self.setup_position_probe_pattern(size - 7, 0)
        self.setup_position_probe_pattern(0, size - 7)
        self.setup_position_adjust_pattern()
        self.setup_timing_pattern()
        self.setup_type_info(test, mask_pattern)
        if version >= 7:
            self.setup_type_number(test)
        if self.data_cache is None:
            self.data_cache = create_data(
                version, self.error_correction, self.data_list)
        self.map_data(self.data_cache, mask_pattern)
        for row in range(size):
            for col in range(size):
                if self.modules[row][col] is None:
                    self.modules[row][col] = False

    def _set(self, row, col, value):
        self.modules[row][col] = value
        self._reserved[row][col] = True

    def setup_position_probe_pattern(self, row, col):
        size = self.modules_count
        for r in range(-1, 8):
            if not 0 <= row + r < size:
                continue
            for c in range(-1, 8):
                if not 0 <= col + c < size:
                    continue
                dark = (
                    (0 <= r <= 6 and c in (0, 6))
                    or (0 <= c <= 6 and r in (0, 6))
                    or (2 <= r <= 4 and 2 <= c <= 4))
                self._set(row + r, col + c, dark)

    def setup_position_adjust_pattern(self):
        positions = _QR_ALIGN[self.version]
        for row in positions:
            for col in positions:
                if self.modules[row][col] is not None:
                    continue
                for r in range(-2, 3):
                    for c in range(-2, 3):
                        self._set(row + r, col + c,
                                  max(abs(r), abs(c)) != 1)

    def setup_timing_pattern(self):
        size = self.modules_count
        for i in range(8, size - 8):
            if self.modules[6][i] is None:
                self._set(6, i, i % 2 == 0)
            if self.modules[i][6] is None:
                self._set(i, 6, i % 2 == 0)

    def setup_type_number(self, test):
        bits = _QR_VERSION_INFO[self.version]
        size = self.modules_count
        for i in range(18):
            dark = not test and ((bits >> i) & 1) == 1
            self._set(i // 3, size - 11 + i % 3, dark)
            self._set(size - 11 + i % 3, i // 3, dark)

    def setup_type_info(self, test, mask_pattern):
        data = (self.error_correction << 3) | mask_pattern
        remainder = data << 10
        for i in range(14, 9, -1):
            if (remainder >> i) & 1:
                remainder ^= G15 << (i - 10)
        bits = ((data << 10) | remainder) ^ G15_MASK
        size = self.modules_count
        for i in range(15):
            dark = not test and ((bits >> i) & 1) == 1
            if i < 6:
                self._set(i, 8, dark)
            elif i < 8:
                self._set(i + 1, 8, dark)
            else:
                self._set(size - 15 + i, 8, dark)
            if i < 8:
                self._set(8, size - i - 1, dark)
            elif i < 9:
                self._set(8, 15 - i - 1 + 1, dark)
            else:
                self._set(8, 15 - i - 1, dark)
        self._set(size - 8, 8, not test)

    def map_data(self, data, mask_pattern):
        size = self.modules_count
        mask = mask_func(mask_pattern)
        bits = []
        for byte in data:
            for i in range(7, -1, -1):
                bits.append(((byte >> i) & 1) == 1)
        bits += [False] * _QR_REMAINDER[self.version]
        index = 0
        col = size - 1
        upward = True
        while col > 0:
            if col == 6:
                col -= 1
            rows = range(size - 1, -1, -1) if upward \
                else range(size)
            for row in rows:
                for c in (col, col - 1):
                    if self.modules[row][c] is None:
                        dark = bits[index] if index < len(bits) \
                            else False
                        index += 1
                        if mask(row, c):
                            dark = not dark
                        self.modules[row][c] = dark
            col -= 2
            upward = not upward

    def get_matrix(self):
        if self.modules is None:
            self.make()
        border = self.border
        size = self.modules_count + border * 2
        matrix = [[False] * size for _ in range(size)]
        for row in range(self.modules_count):
            for col in range(self.modules_count):
                matrix[row + border][col + border] = \
                    self.modules[row][col]
        return matrix

    def active_with_neighbors(self, row, col):
        if self.modules is None:
            self.make()
        return ActiveWithNeighbors(self.modules, row, col)

    def print_ascii(self, out=None, tty=False, invert=False):
        if self.modules is None:
            self.make()
        matrix = self.get_matrix()
        lines = []
        for row in matrix:
            line = ""
            for cell in row:
                dark = cell != invert
                line += "██" if dark else "  "
            lines.append(line)
        text = "\n".join(lines)
        if out is not None:
            out.write(text + "\n")
        else:
            print(text)
        return text

    def print_tty(self, out=None):
        return self.print_ascii(out=out, tty=True)


def _qr_attrs():
    return {
        "QRCode": QRCode, "DataOverflowError": DataOverflowError,
        "ERROR_CORRECT_L": ERROR_CORRECT_L,
        "ERROR_CORRECT_M": ERROR_CORRECT_M,
        "ERROR_CORRECT_Q": ERROR_CORRECT_Q,
        "ERROR_CORRECT_H": ERROR_CORRECT_H,
        "MODE_NUMBER": MODE_NUMBER,
        "MODE_ALPHA_NUM": MODE_ALPHA_NUM,
        "MODE_8BIT_BYTE": MODE_8BIT_BYTE,
        "MODE_KANJI": MODE_KANJI,
        "MODE_SIZE_SMALL": MODE_SIZE_SMALL,
        "MODE_SIZE_MEDIUM": MODE_SIZE_MEDIUM,
        "MODE_SIZE_LARGE": MODE_SIZE_LARGE,
        "PAD0": PAD0, "PAD1": PAD1, "G15": G15,
        "G15_MASK": G15_MASK, "G18": G18,
        "BCH_type_info": BCH_type_info,
        "BCH_type_number": BCH_type_number,
        "ALPHA_NUM": ALPHA_NUM, "RE_ALPHA_NUM": RE_ALPHA_NUM,
        "EXP_TABLE": EXP_TABLE, "LOG_TABLE": LOG_TABLE,
        "PATTERN_POSITION_TABLE": PATTERN_POSITION_TABLE,
        "RS_BLOCK_TABLE": RS_BLOCK_TABLE,
        "RS_BLOCK_OFFSET": RS_BLOCK_OFFSET,
        "BIT_LIMIT_TABLE": BIT_LIMIT_TABLE,
        "NUMBER_LENGTH": NUMBER_LENGTH,
        "BitBuffer": BitBuffer, "Polynomial": Polynomial,
        "QRData": QRData, "RSBlock": RSBlock,
        "ModulesType": ModulesType,
        "ActiveWithNeighbors": ActiveWithNeighbors,
        "rsPoly_LUT": rsPoly_LUT,
        "glog": glog, "gexp": gexp, "BCH_digit": BCH_digit,
        "check_version": check_version,
        "copy_2d_array": copy_2d_array,
        "create_bytes": create_bytes,
        "create_data": create_data,
        "length_in_bits": length_in_bits,
        "lost_point": lost_point, "mask_func": mask_func,
        "mode_sizes_for_version": mode_sizes_for_version,
        "optimal_data_chunks": optimal_data_chunks,
        "optimal_mode": optimal_mode,
        "pattern_position": pattern_position,
        "precomputed_qr_blanks": precomputed_qr_blanks,
        "rs_blocks": rs_blocks,
        "to_bytestring": to_bytestring,
        "bisect_left": _bisect.bisect_left,
        "cast": _typing.cast, "NamedTuple": _typing.NamedTuple,
    }
