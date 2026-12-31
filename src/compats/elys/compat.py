# Elys compat (ZavozDevs/Elys, elys v0.1.1): elys.* packages,
# inline manager surface and relative-import mirrors.
# Upstream module patterns (elys/modules/*.py):
#   from .. import loader, utils[, main, security, translations,
#                     version, emojis]
#   from ..inline.types import InlineCall / BotInlineCall /
#                     BotInlineMessage / InlineMessage
#   from ..types import ElysReplyMarkup
#   from ..security import DEFAULT_PERMISSIONS, SecurityGroup, ...
#   from ..loader import LOADED_MODULES_PATH
#   from ..version import __version__
#   from ..utils.rich import rich_message_to_html
#   import elystl / from elystl.tl.types import Message
# Relative imports resolve to rcub_modules.* (sidecar loads user
# modules as rcub_modules.loaded.<stem>), so every elys-only
# submodule is mirrored there as the SAME module object.
# The known elys tree (_internal/_local_storage/tl_cache/
# dispatcher/configurator/secure/mcub_compat/qr/inline.{bot_pm,
# tl,token_obtainment,screens,manager}) is registered with real
# facades or honest NotImplementedError raisers - never silent
# stub modules that invent classes.


def _elys_database_class():
    """elys.database.Database(client): construction returns the
    sidecar _DB singleton, never a throwaway stub (silent data
    loss)."""
    class ElysDatabase(Database):
        def __new__(cls, *args, **kwargs):
            return _DB

    ElysDatabase.__name__ = "Database"
    ElysDatabase.__qualname__ = "Database"
    return ElysDatabase


# ------------------------------------------------------------------
# pointers: NestedPointer*/PointerTuple/middleware classes
# ------------------------------------------------------------------

def _pointer_classes():
    def _wrap(value, save):
        if isinstance(value, (NestedPointerDict, NestedPointerList)):
            return value
        if isinstance(value, dict):
            return NestedPointerDict(value, save)
        if isinstance(value, list):
            return NestedPointerList(value, save)
        return value

    class NestedPointerDict(dict):
        """Nested dict view whose mutations persist through save."""
        def __init__(self, data, save):
            self._data = data
            self._save = save

        def __getitem__(self, key):
            return _wrap(self._data[key], self._save)

        def __setitem__(self, key, value):
            self._data[key] = value
            self._save()

        def __delitem__(self, key):
            del self._data[key]
            self._save()

        def __contains__(self, key):
            return key in self._data

        def __iter__(self):
            return iter(self._data)

        def __len__(self):
            return len(self._data)

        def __repr__(self):
            return repr(self._data)

        def __eq__(self, other):
            return self._data == (
                other._data if isinstance(other, NestedPointerDict)
                else other)

        def get(self, key, default=None):
            return _wrap(self._data[key], self._save) \
                if key in self._data else default

        def setdefault(self, key, default=None):
            existed = key in self._data
            value = self._data.setdefault(key, default)
            if not existed:
                self._save()
            return _wrap(value, self._save)

        def pop(self, key, *args):
            value = self._data.pop(key, *args)
            self._save()
            return value

        def popitem(self):
            value = self._data.popitem()
            self._save()
            return value

        def update(self, *args, **kwargs):
            self._data.update(*args, **kwargs)
            self._save()

        def clear(self):
            self._data.clear()
            self._save()

        def keys(self):
            return self._data.keys()

        def values(self):
            return (_wrap(v, self._save)
                    for v in self._data.values())

        def items(self):
            return ((k, _wrap(v, self._save))
                    for k, v in self._data.items())

        def copy(self):
            return dict(self._data)

    class NestedPointerList(list):
        def __init__(self, data, save):
            self._data = data
            self._save = save

        def __getitem__(self, index):
            value = self._data[index]
            if isinstance(index, slice):
                return [_wrap(v, self._save) for v in value]
            return _wrap(value, self._save)

        def __setitem__(self, index, value):
            self._data[index] = value
            self._save()

        def __delitem__(self, index):
            del self._data[index]
            self._save()

        def __iter__(self):
            return (_wrap(v, self._save) for v in self._data)

        def __len__(self):
            return len(self._data)

        def __contains__(self, item):
            return item in self._data

        def __repr__(self):
            return repr(self._data)

        def __eq__(self, other):
            return self._data == (
                other._data if isinstance(other, NestedPointerList)
                else other)

        def append(self, value):
            self._data.append(value)
            self._save()

        def extend(self, values):
            self._data.extend(values)
            self._save()

        def insert(self, index, value):
            self._data.insert(index, value)
            self._save()

        def remove(self, value):
            self._data.remove(value)
            self._save()

        def pop(self, index=-1):
            value = self._data.pop(index)
            self._save()
            return value

        def clear(self):
            self._data.clear()
            self._save()

        def sort(self, *args, **kwargs):
            self._data.sort(*args, **kwargs)
            self._save()

        def reverse(self):
            self._data.reverse()
            self._save()

        def copy(self):
            return list(self._data)

    class PointerTuple(tuple):
        """Tuple pointer: immutable view over the stored list."""
        def __new__(cls, setter, initial=None):
            return super().__new__(cls, tuple(initial or ()))

        def __init__(self, setter, initial=None):
            self._setter = setter

        @property
        def data(self):
            return tuple(self)

        def totuple(self):
            return tuple(self)

    class BaseSerializingMiddlewareDict:
        def __init__(self, pointer):
            self._pointer = pointer

        def serialize(self, item):
            raise NotImplementedError

        def deserialize(self, item):
            raise NotImplementedError

        def __getitem__(self, key):
            return self.deserialize(self._pointer[key])

        def __setitem__(self, key, value):
            self._pointer[key] = self.serialize(value)

        def __delitem__(self, key):
            del self._pointer[key]

        def __iter__(self):
            for key, value in self._pointer.items():
                yield (key, self.deserialize(value))

        def __len__(self):
            return len(self._pointer)

        def __contains__(self, item):
            return item in self._pointer

        def __str__(self):
            return "%s(%s)" % (self.__class__.__name__, self._pointer)

        __repr__ = __str__

        def pop(self, key):
            return self.deserialize(self._pointer.pop(key))

        def popitem(self):
            return self.deserialize(self._pointer.popitem())

        def get(self, key, default=None):
            return self.deserialize(self._pointer[key]) \
                if key in self._pointer else default

        def setdefault(self, key, default=None):
            return self.deserialize(self._pointer.setdefault(
                key, self.serialize(default)))

        def clear(self):
            self._pointer.clear()

        def todict(self):
            return {key: self.deserialize(value)
                    for key, value in self._pointer.data.items()}

        def keys(self):
            return self._pointer.keys()

        def values(self):
            return (self.deserialize(value)
                    for value in self._pointer.values())

    class BaseSerializingMiddlewareList:
        def __init__(self, pointer):
            self._pointer = pointer

        def serialize(self, item):
            raise NotImplementedError

        def deserialize(self, item):
            raise NotImplementedError

        def remove(self, item):
            self._pointer.remove(self.serialize(item))

        def pop(self, index):
            return self.deserialize(self._pointer.pop(index))

        def insert(self, index, item):
            self._pointer.insert(index, self.serialize(item))

        def append(self, item):
            self._pointer.append(self.serialize(item))

        def extend(self, items):
            self._pointer.extend(
                [self.serialize(item) for item in items])

        def __getitem__(self, key):
            return self.deserialize(self._pointer[key])

        def __setitem__(self, key, value):
            self._pointer[key] = self.serialize(value)

        def __delitem__(self, key):
            del self._pointer[key]

        def __iter__(self):
            return (self.deserialize(item) for item in self._pointer)

        def __len__(self):
            return len(self._pointer)

        def __contains__(self, item):
            return self.serialize(item) in self._pointer

        def __reversed__(self):
            return (self.deserialize(item)
                    for item in reversed(self._pointer))

        def __str__(self):
            return "%s(%s)" % (self.__class__.__name__, self._pointer)

        __repr__ = __str__

        def tolist(self):
            return [self.deserialize(item)
                    for item in self._pointer.data]

    class NamedTupleMiddlewareList(BaseSerializingMiddlewareList):
        def __init__(self, pointer, item_type):
            super().__init__(pointer)
            self._item_type = item_type

        def serialize(self, item):
            return item._asdict()

        def deserialize(self, item):
            return self._item_type(**item)

    class NamedTupleMiddlewareDict(BaseSerializingMiddlewareDict):
        def __init__(self, pointer, item_type):
            super().__init__(pointer)
            self._item_type = item_type

        def serialize(self, item):
            return item._asdict()

        def deserialize(self, item):
            return self._item_type(**item)

    return {
        "PointerDict": PointerDict, "PointerList": PointerList,
        "PointerTuple": PointerTuple,
        "NestedPointerDict": NestedPointerDict,
        "NestedPointerList": NestedPointerList,
        "BaseSerializingMiddlewareDict":
            BaseSerializingMiddlewareDict,
        "BaseSerializingMiddlewareList":
            BaseSerializingMiddlewareList,
        "NamedTupleMiddlewareDict": NamedTupleMiddlewareDict,
        "NamedTupleMiddlewareList": NamedTupleMiddlewareList,
    }


# ------------------------------------------------------------------
# emojis: registry + render/clean/get/convert (upstream semantics)
# ------------------------------------------------------------------

# alias -> (emoji_id, fallback, aliases); mirrored from upstream
# elys/emojis.yml (all 190 entries).
_ELYS_EMOJI_REGISTRY = {
    'stop': ('5210952531676504517', '🚫', ('ban', 'error', 'no')),
    'cross': ('5287372146039861774', '❌', ('fail', 'wrong')),
    'check': ('5118861066981344121', '✅', ('ok',)),
    'done': ('5427295759567449937', '✅', ('ok_done', 'reboot_done')),
    'warn': ('5312383351217201533', '⚠️', ('warning', 'alert')),
    'exclamation': ('5775887550262546277', '❗', ('important',)),
    'double_exclamation': ('5440660757194744323', '‼️', ()),
    'grey_exclamation': ('5355133243773435190', '❕', ()),
    'question': ('5382187118216879236', '❓', ('help',)),
    'grey_question': ('6019130940012370273', '❔', ()),
    'info': ('5879813604068298387', 'ℹ️', ()),
    'info_topic': ('5258503720928288433', 'ℹ️', ()),
    'tip': ('5472146462362048818', '💡', ('bulb', 'idea')),
    'bullet': ('5253713110111365241', '▫️', ('small_square',)),
    'white_circle': ('5228879218363872764', '⚪', ()),
    'green_circle': ('5427009714745541184', '🟢', ()),
    'blue_circle': ('5784891605601225888', '🔵', ()),
    'gear': ('5341715473882955310', '⚙️', ('settings',)),
    'sync': ('5774134533590880843', '🔄', ('reload', 'refresh')),
    'repeat': ('5253464392850221514', '🔁', ()),
    'wait': ('5451732530048802485', '⏳', ('hourglass',)),
    'clock': ('5345778951031658558', '🕖', ('time',)),
    'search': ('5873225338984599714', '🔍', ()),
    'inspect': ('5337183664630709422', '🔎', ('zoom_in',)),
    'trash': ('5465665476971471368', '🗑ï¸\x8f', ('delete',)),
    'flash': ('5256099067523510898', '⚡', ('bolt', 'lightning')),
    'fire': ('5253877736207821121', '🔥', ()),
    'recycle': ('5318933532825888187', '♻️', ()),
    'warn_security': ('5447644880824181073', '⚠️', ('warning_security', 'warn_sec')),
    'warn_verify': ('5188463524568926712', '⚠️', ('warning_verify',)),
    'exclamation_branch': ('5253864872780769235', '❗️', ('important_branch',)),
    'check_repo': ('5784993237412351403', '✅', ('check_modules', 'check_alt')),
    'check_test': ('5332533929020761310', '✅', ('check_debug',)),
    'check_eval': ('5197688912457245639', '✅', ('eval_success',)),
    'check_branch': ('5255813619702049821', '✅', ('done_branch',)),
    'check_terminal': ('5314250708508220914', '✅', ('done_terminal',)),
    'stop_rpc': ('5877477244938489129', '🚫', ('rpc_fail',)),
    'stop_info': ('5472267631979405211', '🚫', ('ban_info',)),
    'cross_info': ('5465665476971471368', '❌', ('fail_info',)),
    'cross_lib': ('5404553572727660202', '❌', ('fail_lib',)),
    'question_approve': ('5467666648263564704', '❓', ('help_approve',)),
    'wait_terminal': ('5213452215527677338', '⏳', ('wait_alt',)),
    'clock_fw': ('5877458226823302157', '🕒', ('clock_three',)),
    'loading_clock': ('5325792861885570739', '🕔', ('installing_clock',)),
    'gear_branch': ('5253952855185829086', '⚙️', ('settings_branch',)),
    'gear_main': ('5231065262228250587', '⚙', ('settings_main',)),
    'bullet_security': ('4974264756668990388', '▫️', ('bullet_sgroup',)),
    'bullet_dot': ('4974307891025543730', '▫️', ('bullet_user',)),
    'bullet_settings': ('4974259868996207180', '▪️', ('small_black_square',)),
    'bullet_square': ('5238035813761069618', '◼️', ('black_medium_square',)),
    'bullet_circle': ('5238160913273502720', '⚫', ('black_circle',)),
    'bullet_small': ('5238094680582823847', '▪️', ('black_small_square',)),
    'bullet_white': ('5197195523794157505', '▫️', ('white_small_square',)),
    'flash_ping': ('5920515922505765329', '⚡️', ('lightning_ping',)),
    'clock_uptime': ('5900104897885376843', '🕓', ('clock_four',)),
    'lock': ('5870704313440932932', '🔒', ('locked',)),
    'unlock': ('5472308992514464048', '🔓', ()),
    'keylock': ('5472308992514464048', '🔐', ('sec_rules', 'key')),
    'shield': ('5253780051471642059', '🛡ï¸\x8f', ('protect',)),
    'perms': ('5870450390679425417', '🗒ï¸\x8f', ('note', 'notepad')),
    'lock_protect': ('6003424016977628379', '🔒', ('lock_core', 'lock_alt')),
    'lock_terminal': ('5472308992514464048', '🔐', ('keylock_terminal', 'auth_lock')),
    'users_security': ('6037355667365300960', '👥', ('group_security',)),
    'user_security': ('6037122016849432064', '👤', ('member_security',)),
    'shield_branch': ('5253780051471642059', '🛡️', ('shield_alt',)),
    'owner': ('5386399931378440814', '😎', ('cool',)),
    'user': ('5883964170268840032', '👤', ()),
    'users': ('5870772616305839506', '👥', ('group',)),
    'bot': ('5372981976804366741', '🤖', ('robot',)),
    'bot_info': ('5931415565955503486', '🤖', ('bot_stat', 'bot_blue')),
    'bot_info_alt': ('5819078828017849357', '🤖', ('bot_stat_alt',)),
    'user_info': ('5879770735999717115', '👤', ('user_stat',)),
    'owner_dev': ('5474667187258006816', '😎', ('sunglasses_dev',)),
    'owner_designer': ('5472238129849048175', '😎', ('sunglasses_designer',)),
    'star': ('5246701816518843050', '⭐', ()),
    'glowing_star': ('5237990626410142523', '🌟', ('star_glow',)),
    'sparkles': ('5249255582598210678', '✨', ()),
    'magic': ('5469791106591890404', '🪄', ('wand',)),
    'stealth': ('5870903672937911120', '🕶ï¸\x8f', ('glasses',)),
    'rocket': ('5431736674147114227', '🚀', ()),
    'party': ('5436040291507247633', '🎉', ('tada',)),
    'diamond': ('5471952986970267163', '💎', ('gem',)),
    'money': ('5404553572727660202', '💰', ()),
    'heart': ('5238125033116705019', '❤️', ()),
    'heart_hands': ('5287454910059654880', '🫶', ()),
    'star_loader': ('5134452506935427991', '🌟', ('glowing_star_loader', 'star_aliases')),
    'star_repo': ('5429092129638980960', '🌟', ('glowing_star_repo',)),
    'star_beta': ('5465188915990255885', '🌟', ('glowing_star_beta',)),
    'star_choose': ('5363805650327450240', '🌟', ('glowing_star_choose',)),
    'star_test': ('5350594756126721186', '🌟', ('glowing_star_test',)),
    'star_quickstart': ('5463379725441341739', '🌟', ('glowing_star_qs',)),
    'star_update': ('5465496001856950230', '🌟', ('glowing_star_no_update',)),
    'star_subscribe': ('5435957248314579621', '⭐️', ('star_channel',)),
    'dizzy_sparkle': ('5469741319330996757', '💫', ('sparkle_dizzy', 'dizzy_alt')),
    'party_inline': ('6318792204118656433', '🎉', ('party_bot',)),
    'rocket_restart': ('5875145601682771643', '🚀', ('launch_restart',)),
    'logo_star_1': ('5247212990641514265', '⭐️', ('elys_logo_star_1',)),
    'logo_star_2': ('5249364352644981683', '⭐️', ('elys_logo_star_2',)),
    'logo_star_3': ('5249140597733761149', '⭐️', ('elys_logo_star_3',)),
    'logo_star_4': ('5246996296656531063', '⭐️', ('elys_logo_star_4',)),
    'heart_info': ('5224219153077914783', '❤️', ()),
    'purple_heart_info': ('5449468596952507859', '💜', ()),
    'orange_heart_info': ('5449599833973203438', '🧡', ()),
    'folder': ('5256113064821926998', '📁', ()),
    'folders': ('5431736674147114227', '🗂ï¸\x8f', ('card_index',)),
    'package': ('5431736674147114227', '📦', ('module', 'box')),
    'theme': ('5249090625789271993', '🖌ï¸\x8f', ('brush',)),
    'palette': ('5249090625789271993', '🎨', ()),
    'wrench': ('5249457712349097667', '🔧', ()),
    'globe': ('6037284117505116849', '🌐', ('lang', 'web')),
    'chat': ('6037254263187443802', '💬', ('speech',)),
    'book': ('5208634061085492935', '📖', ()),
    'memo': ('5424772191403143504', '📝', ('pencil',)),
    'newspaper': ('5434144690511290129', '📰', ()),
    'keyboard': ('5472111548572900003', '⌨️', ()),
    'laptop': ('5472146462362048818', '💻', ('computer', 'platform')),
    'device': ('5431736674147114227', '📱', ('phone',)),
    'new': ('5361979468887893611', '🆕', ('new_badge',)),
    'watch': ('5424885441100782420', '👀', ('eyes',)),
    'loading': ('5346022209389372742', '🤔', ('expressive_loading', 'md3_loading', 'load', 'loader_loading')),
    'wave_loading': ('5345988476716226868', '🤔', ('wavy_loading', 'wave_load', 'requirements_loading')),
    'dizzy': ('5134202243486057363', '💫', ('spark',)),
    'cold_face': ('5452023368054216810', '🥶', ()),
    'wave': ('5424885441100782420', '👋', ('hello',)),
    'loudspeaker': ('6019094432790354513', '📢', ()),
    'silent': ('6010394680179562842', '😶', ()),
    'camera': ('5778335621491723621', '📷', ()),
    'chart': ('5931472654660800739', '📊', ()),
    'link': ('4916086774649848789', '🔗', ()),
    'roller_coaster': ('5440551785284510215', '🎢', ()),
    'statue': ('5454219968948229067', '🗽', ()),
    'melting_face': ('5325787248363314644', '🫠', ()),
    'tipping_hand': ('4940480187436369099', '💁â\x80\x8dâ\x99\x80ï¸\x8f', ()),
    'dumpling': ('5382337996123020810', '🥟', ()),
    'pirate_flag': ('5386372293263892965', '🏴â\x80\x8dâ\x98\xa0ï¸\x8f', ()),
    'folder_elys': ('5289608677244811430', '📁', ('folder_settings',)),
    'folder_config': ('5433653135799228968', '📁', ('folder_cfg',)),
    'folders_repo': ('5873153278023307367', '🗂️', ('cards_repo',)),
    'package_loader': ('5341492148468465410', '📦', ('depends_package', 'folder_package')),
    'package_result': ('5258270535710317499', '📦', ('box_result',)),
    'chat_help': ('6019151079114021083', '💬', ('offchats_bubble',)),
    'book_inline': ('5226512880362332956', '📖', ('book_failed',)),
    'tip_quickstart': ('5456178297941561360', '💡', ('bulb_quickstart',)),
    'sync_info': ('5843799474362652262', '🔄', ('refresh_info', 'sync_stat')),
    'shield_info': ('5931409969613116639', '🛡', ('shield_stat',)),
    'shield_info_alt': ('5926783847453692661', '🛡', ('shield_stat_alt',)),
    'thumbup_invoke': ('5215519585150706301', '👍', ('invoke_ok',)),
    'phone_info': ('5407025283456835913', '📱', ()),
    'cat_info': ('6334750507294262724', '🐈⬛', ()),
    'eagle_info': ('5427286516797831670', '🦅', ()),
    'whale_info': ('5431815452437257407', '🐳', ()),
    'arm_info': ('5386766919154016047', '🦾', ()),
    'ferris_info': ('5226711870492126219', '🎡', ()),
    'laptop_info': ('5469825590884310445', '💻', ()),
    'apple_info': ('5372908412604525258', '🍏', ()),
    'juice_info': ('5422884965593397853', '🧃', ()),
    'cloud_face_info': ('5370547013815376328', '😶🌫️', ()),
    'penguin_info': ('5361541227604878624', '🐧', ()),
    'train_info': ('5359595190807962128', '🚂', ()),
    'storm_info': ('5282731554135615450', '🌩', ()),
    'clover_info': ('5395325195542078574', '🍀', ()),
    'num_1': ('5456197350416486261', '1️⃣', ()),
    'num_2': ('5456261689026581678', '2️⃣', ()),
    'num_3': ('5458366235886522404', '3️⃣', ()),
    'num_4': ('5456207331920483861', '4️⃣', ()),
    'num_5': ('5456185418997340146', '5️⃣', ()),
    'thumbup': ('5197474765387864959', '👍', ('like',)),
    'ok_hand': ('5458450833857322148', '👌', ()),
    'point_up': ('5355133243773435190', '☝️', ()),
    'hand_up': ('5469718869536940860', '👆', ()),
    'shrug': ('5427052514094619126', '🤷â\x80\x8dâ\x99\x80ï¸\x8f', ()),
    'peace_info': ('5469986291380657759', '✌️', ()),
    'flag_gb': ('6323589145717376403', '🇬🇧', ()),
    'flag_uz': ('6323430017179059570', '🇺🇿', ()),
    'flag_ru': ('6323139226418284334', '🇷🇺', ()),
    'flag_ua': ('5276140694891666474', '🇺🇦', ()),
    'flag_it': ('6323471399188957082', '🇮🇹', ()),
    'flag_es': ('6323447995878606497', '🇪🇸', ()),
    'flag_fr': ('6323381024470337090', '🇫🇷', ()),
    'flag_de': ('6323412351710134444', '🇩🇪', ()),
    'flag_tr': ('6323362143785718617', '🇹🇷', ()),
    'flag_jp': ('6323362143785718617', '🇯🇵', ()),
    'flag_kz': ('5228718354658769982', '🇰🇿', ('kz',)),
    'flag_by': ('6323267978775234907', '🇧🇾', ()),
    'flag_pl': ('6323267978775234907', '🇵🇱', ()),
    'platform_termux': ('5395745114494624362', '🌼', ('termux',)),
    'platform_linux': ('5458877818031077824', '🐧', ('linux',)),
    'platform_wsl': ('5350588498359377932', '🪐', ('wsl',)),
    'platform_android': ('5276415504079164229', '❤️🔥', ('android',)),
    'platform_docker': ('5352678227582152630', '🐳', ('docker',)),
}

_ELYS_EMOJI_TOKEN_RE = re.compile(
    r"\{(?:e|emoji):([a-zA-Z0-9_]+)\}", re.IGNORECASE)
_ELYS_CONVERT_TG_RE = re.compile(
    r"<(?P<tag>tg-emoji|emoji|e)\b[^>]*\b"
    r"(?:emoji[-_]?id|document[-_]?id|id)=[\"']?(?P<id>\d+)[\"']?"
    r"[^>]*>(?P<text>.*?)</(?P=tag)>",
    re.IGNORECASE | re.DOTALL)
_ELYS_CONVERT_A_RE = re.compile(
    r"<a\b[^>]*\bhref=[\"']?tg://emoji\?id=(?P<id>\d+)[\"']?"
    r"[^>]*>(?P<text>.*?)</a>",
    re.IGNORECASE | re.DOTALL)


def _elys_emojis_attrs():
    registry = {}
    symbol_to_alias = {}
    for name, (emoji_id, fallback, aliases) in \
            _ELYS_EMOJI_REGISTRY.items():
        for alias in (name,) + tuple(aliases):
            registry[alias.lower()] = (str(emoji_id), fallback)
        if emoji_id and str(emoji_id) not in registry:
            registry[str(emoji_id)] = (str(emoji_id), fallback)
        clean = fallback.replace("\ufe0f", "")
        if clean and clean not in symbol_to_alias:
            symbol_to_alias[clean] = name
        if fallback and fallback not in symbol_to_alias:
            symbol_to_alias[fallback] = name
    state = {"alt": None}

    def set_alt_emoji_format(enabled):
        state["alt"] = bool(enabled)

    def is_alt_emoji_format():
        if state["alt"] is not None:
            return state["alt"]
        env = os.environ.get("Settings.alt_emoji_format") or \
            os.environ.get("ELYS_ALT_EMOJI_FORMAT")
        if env is not None:
            return env.strip().lower() in (
                "true", "1", "yes", "y", "on")
        return False

    def convert_to_alt_emoji(text):
        if not isinstance(text, str):
            return text
        return _ELYS_CONVERT_TG_RE.sub(
            r'<a href="tg://emoji?id=\g<id>">\g<text></a>', text)

    def convert_to_tg_emoji(text):
        if not isinstance(text, str):
            return text
        return _ELYS_CONVERT_A_RE.sub(
            r'<tg-emoji emoji-id="\g<id>">\g<text></tg-emoji>', text)

    def format_custom_emoji(emoji_id, fallback="🙂", alt_format=None):
        use_alt = is_alt_emoji_format() if alt_format is None \
            else alt_format
        if use_alt:
            return '<a href="tg://emoji?id=%s">%s</a>' % (
                emoji_id, fallback)
        return '<tg-emoji emoji-id="%s">%s</tg-emoji>' % (
            emoji_id, fallback)

    def get_emoji(name, use_custom=True, alt_format=None):
        data = registry.get(str(name).lower())
        if not data:
            return "{e:%s}" % name
        emoji_id, fallback = data
        if use_custom and emoji_id:
            return format_custom_emoji(
                emoji_id, fallback, alt_format=alt_format)
        return fallback

    def render_emojis(text, use_custom=True, alt_format=None):
        if not isinstance(text, str):
            return text
        use_alt = is_alt_emoji_format() if alt_format is None \
            else alt_format
        lowered = text.lower()
        if "{e:" not in lowered and "{emoji:" not in lowered:
            if use_alt and ("<tg-emoji" in lowered
                            or "<emoji" in lowered):
                return convert_to_alt_emoji(text)
            # Legacy <emoji> tags still strip (sanitise_text relies
            # on it); tg-emoji tags pass through untouched.
            return re.sub(r"</?emoji(?:\s[^>]*)?>", "", text)

        def _replace(match):
            token = match.group(1).lower()
            if token in registry:
                emoji_id, fallback = registry[token]
                if use_custom and emoji_id:
                    return format_custom_emoji(
                        emoji_id, fallback, alt_format=use_alt)
                return fallback
            return match.group(0)

        result = _ELYS_EMOJI_TOKEN_RE.sub(_replace, text)
        if use_alt and ("<tg-emoji" in result.lower()
                        or "<emoji" in result.lower()):
            result = convert_to_alt_emoji(result)
        return result

    def clean_emojis(text):
        if not isinstance(text, str):
            return text
        text = render_emojis(text, use_custom=False)
        text = re.sub(
            r"<(?P<tag>tg-emoji|emoji|e)\b[^>]*>(.*?)</(?P=tag)>",
            r"\2", text, flags=re.IGNORECASE | re.DOTALL)
        return _ELYS_CONVERT_A_RE.sub(r"\g<text>", text)

    class _EmojiAccessor:
        def __getattr__(self, name):
            if name.lower() in registry:
                return get_emoji(name.lower())
            raise AttributeError(
                "No emoji alias registered with name '%s'" % name)

        def __getitem__(self, name):
            return self.__getattr__(name)

    accessor = _EmojiAccessor()
    return {
        "EMOJI_REGISTRY": registry,
        "SYMBOL_TO_ALIAS": symbol_to_alias,
        "EMOJI_TOKEN_RE": _ELYS_EMOJI_TOKEN_RE,
        "CONVERT_TG_EMOJI_RE": _ELYS_CONVERT_TG_RE,
        "CONVERT_A_EMOJI_RE": _ELYS_CONVERT_A_RE,
        "render_emojis": render_emojis,
        "clean_emojis": clean_emojis,
        "get_emoji": get_emoji,
        "format_custom_emoji": format_custom_emoji,
        "convert_to_alt_emoji": convert_to_alt_emoji,
        "convert_to_tg_emoji": convert_to_tg_emoji,
        "set_alt_emoji_format": set_alt_emoji_format,
        "is_alt_emoji_format": is_alt_emoji_format,
        "E": accessor, "emoji": accessor, "emojis": accessor,
    }


# ------------------------------------------------------------------
# log: real ElysException + TelegramLogsHandler + helpers
# ------------------------------------------------------------------

def _elys_override_text(exception):
    if isinstance(exception, (TimeoutError, asyncio.TimeoutError)):
        return ("✈️ <b>You have problems with internet connection "
                "on your server.</b>")
    if isinstance(exception, ModuleNotFoundError):
        text = "".join(traceback.format_exception_only(
            type(exception), exception))
        return "📦 %s" % text.split(":", 1)[-1].strip()
    if type(exception).__name__ == "CoreOverwriteError":
        return "⚠️ %s" % exception
    if "TRANSLATION_TIMEOUT" in str(exception):
        return ("🕓 <b>Telegram translation service timed out. "
                "Please try again later.</b>")
    seconds = getattr(exception, "seconds", None)
    if type(exception).__name__ in ("FloodWaitError", "FloodWait") \
            and seconds is not None:
        return ("✋ <b>Bot is hitting limits and got %s seconds "
                "floodwait</b>" % seconds)
    return None


class _ElysException:
    """Upstream elys.log.ElysException container (not an Exception
    subclass): message + full_stack + sysinfo."""

    def __init__(self, message, full_stack, sysinfo=None):
        self.message = message
        self.full_stack = full_stack
        self.sysinfo = sysinfo
        self.debug_url = None

    @classmethod
    def from_exc_info(cls, exc_type, exc_value, tb, stack=None,
                      comment=None):
        full_traceback = "".join(traceback.format_exception(
            exc_type, exc_value, tb)).replace(
                "Traceback (most recent call last):\n", "")
        line_regex = re.compile(
            r'  File "(.*?)", line ([0-9]+), in (.+)')

        def format_line(line):
            filename_, lineno_, name_ = \
                line_regex.search(line).groups()
            return ("👉 <code>%s:%s</code> <b>in</b> <code>%s</code>"
                    % (_html.escape(filename_, quote=False), lineno_,
                       _html.escape(name_, quote=False)))

        filename = lineno = func_name = None
        for line in reversed(full_traceback.splitlines()):
            match = line_regex.search(line)
            if match:
                filename, lineno, func_name = match.groups()
                break
        formatted = "\n".join(
            format_line(line) if line_regex.search(line)
            else "<code>%s</code>" % _html.escape(line, quote=False)
            for line in full_traceback.splitlines())
        message = _elys_override_text(exc_value) or (
            "<b>🎯 Source:</b> <code>%s:%s</code><b> in</b> "
            "<code>%s</code>\n<b>❓ Error:</b> "
            "<pre><code class=\"language-python\">%s</code></pre>%s"
            % (_html.escape(str(filename), quote=False), lineno,
               _html.escape(str(func_name), quote=False),
               _html.escape("".join(
                   traceback.format_exception_only(
                       exc_type, exc_value)).strip(), quote=False),
               ("\n💭 <b>Message:</b> <code>%s</code>"
                % _html.escape(str(comment), quote=False))
               if comment else ""))
        return cls(message=message, full_stack=formatted,
                   sysinfo=(exc_type, exc_value, tb))


_ElysException.__name__ = "ElysException"
_ElysException.__qualname__ = "ElysException"


def _elys_getlines(filename, module_globals=None):
    import linecache
    try:
        if filename.startswith("<") and filename.endswith(">"):
            module = filename[1:-1].split(maxsplit=1)[-1]
            mod = sys.modules.get(module)
            loader = getattr(mod, "__loader__", None)
            if loader is not None and hasattr(loader, "get_source"):
                source = loader.get_source(module)
                if source:
                    return [line + "\n"
                            for line in source.splitlines()]
    except Exception:
        pass
    return linecache.getlines(filename, module_globals)


class _ElysTelegramLogsHandler(logging.Handler):
    """Buffering handler (upstream shape); no TG log chat in RCUB,
    records buffer for dumps() and forward to targets."""

    def __init__(self, targets=(), capacity=7000):
        super().__init__(0)
        self.buffer = []
        self.handledbuffer = []
        self._queue = []
        self._mods = {}
        self.tg_buff = []
        self.force_send_all = False
        self.tg_level = 20
        self.ignore_common = False
        self.targets = tuple(targets or ())
        self.capacity = capacity
        self.lvl = logging.NOTSET
        self._task = None

    def emit(self, record):
        if not hasattr(record, "elys_caller"):
            record.elys_caller = None
        if not hasattr(record, "ataraxia_caller"):
            record.ataraxia_caller = None
        self.buffer.append(record)
        overflow = len(self.buffer) + len(self.handledbuffer) \
            - self.capacity
        if overflow > 0:
            del self.handledbuffer[:overflow]
            overflow = len(self.buffer) - self.capacity
            if overflow > 0:
                del self.buffer[:overflow]
        for target in self.targets:
            try:
                if record.levelno >= target.level:
                    target.handle(record)
            except Exception:
                pass

    def dumps(self, lvl=0, client_id=None):
        formatter = self.targets[0].formatter if self.targets \
            and self.targets[0].formatter else logging.Formatter(
                "%(levelname)s %(name)s: %(message)s")
        return [
            formatter.format(record)
            for record in (self.buffer + self.handledbuffer)
            if record.levelno >= lvl
            and (not getattr(record, "elys_caller", None)
                 or client_id == record.elys_caller)
        ]

    def install_tg_log(self, mod):
        self._mods[getattr(mod, "tg_id", None)] = mod

    def get_logid_by_client(self, client_id):
        return self._mods[client_id].logchat

    async def get_logs_topic_id_by_client(self, client_id):
        mod = self._mods[client_id]
        return await _UTILS_ATTRS["get_topic_id"](mod.db, "Logs")

    async def queue_poller(self):
        return None

    async def sender(self):
        self.tg_buff = []
        return None

    def setLevel(self, level):
        self.lvl = level
        super().setLevel(level)


def _elys_log_init():
    """Attach handler to the elys logger only; upstream init()
    hijacks root logging, which fights the sidecar streams."""
    logger = logging.getLogger("elys")
    for handler in logger.handlers:
        if isinstance(handler, _ElysTelegramLogsHandler):
            return handler
    handler = _ElysTelegramLogsHandler((), 7000)
    logger.addHandler(handler)
    return handler



# ------------------------------------------------------------------
# inline mixins + bot-update handler registry + FSM
# ------------------------------------------------------------------

def _bot_update_type_value(update_type):
    value = getattr(update_type, "value", update_type)
    return str(value)


def _register_bot_update_handler(handler_id, update_type=None,
                                 handler=None, **kwargs):
    """elys InlineManager.register_bot_update_handler(handler_id,
    update_type, handler). Also accepts the hikka-compat shape
    register_bot_update_handler(handler, update_type=...).
    Handlers land in _STATE.bot_update_handlers, which the
    sidecar fires for inline_query/callback_query/
    chosen_inline_result; other types stay registered-only."""
    if callable(handler_id) and handler is None:
        handler = handler_id
        handler_id = kwargs.get("handler_id") or uuid.uuid4().hex
        if update_type is None:
            update_type = kwargs.get("update_type") or \
                kwargs.get("types") or "inline_query"
    if handler is None or not callable(handler):
        logging.getLogger("elys.inline").warning(
            "register_bot_update_handler without callable handler "
            "(handler_id=%s)", handler_id)
        return None
    types_ = update_type if isinstance(
        update_type, (list, tuple, set)) else [update_type]
    values = [_bot_update_type_value(t) for t in types_ if t]
    valid = {member.value for member in BOT_UPDATE_TYPES}
    values = [v for v in values if v in valid]
    if not values:
        logging.getLogger("elys.inline").warning(
            "Unsupported bot update type: %s (handler_id=%s)",
            update_type, handler_id)
        return None
    _STATE.bot_update_handlers = [
        entry for entry in _STATE.bot_update_handlers
        if entry.get("id") != handler_id]
    _STATE.bot_update_handlers.append({
        "handler": handler, "module": "elys.inline",
        "name": str(handler_id), "types": values,
        "id": handler_id})
    return handler_id


def _unregister_bot_update_handler(handler_id):
    before = len(_STATE.bot_update_handlers)
    _STATE.bot_update_handlers = [
        entry for entry in _STATE.bot_update_handlers
        if entry.get("id") != handler_id]
    return len(_STATE.bot_update_handlers) != before


def _patch_inline_manager_surface():
    """self.inline is the _InlineProxy singleton: give it the
    elys manager methods it lacks (bot-update registry, FSM with
    upstream semantics), guarded so sidecar implementations win."""
    if not hasattr(_INLINE, "register_bot_update_handler"):
        _INLINE.register_bot_update_handler = \
            _register_bot_update_handler
    if not hasattr(_INLINE, "unregister_bot_update_handler"):
        _INLINE.unregister_bot_update_handler = \
            _unregister_bot_update_handler
    if not hasattr(_INLINE, "fsm"):
        _INLINE.fsm = _FSM_STATES
    if getattr(_INLINE, "_rcub_elys_fsm_patched", False):
        return

    def set_fsm_state(user, state=None, **kwargs):
        if not isinstance(user, (str, int)):
            logging.getLogger("elys.inline").error(
                "Invalid type for `user` in `set_fsm_state`. "
                "Expected `str` or `int`, got %s", type(user))
            return False
        if not isinstance(state, (str, bool)):
            logging.getLogger("elys.inline").error(
                "Invalid type for `state` in `set_fsm_state`. "
                "Expected `str` or `bool`, got %s", type(state))
            return False
        if state:
            _FSM_STATES[str(user)] = state
        else:
            _FSM_STATES.pop(str(user), None)
        return True

    def get_fsm_state(user, default=False, **kwargs):
        if not isinstance(user, (str, int)):
            logging.getLogger("elys.inline").error(
                "Invalid type for `user` in `get_fsm_state`. "
                "Expected `str` or `int`, got %s", type(user))
            return False
        return _FSM_STATES.get(str(user), default)

    _INLINE.set_fsm_state = set_fsm_state
    _INLINE.get_fsm_state = get_fsm_state
    _INLINE.ss = set_fsm_state
    _INLINE.gs = get_fsm_state
    _INLINE._rcub_elys_fsm_patched = True


def _elys_inline_classes():
    """elys.inline.{core,form,gallery,list,events,utils,bot_pm,
    token_obtainment} mixins bound to the _InlineProxy singleton,
    subclassing InlineUnit like upstream."""
    proxy = _INLINE
    _patch_inline_manager_surface()

    class Form(InlineUnit):
        form = staticmethod(proxy.form)

    class Gallery(InlineUnit):
        gallery = staticmethod(proxy.gallery)

    class ListGalleryHelper:
        def __init__(self, lst):
            self._list = list(lst or [])
            self._index = 0

        def __call__(self):
            if not self._list:
                return ""
            value = self._list[self._index % len(self._list)]
            self._index += 1
            return value

        def by_index(self, index):
            return self._list[index] if self._list else ""

    class List(InlineUnit):
        list = staticmethod(proxy.list)

    class QueryGallery(InlineUnit):
        query_gallery = staticmethod(proxy.query_gallery)
        gallery = staticmethod(proxy.gallery)

    class Events(InlineUnit):
        register_bot_update_handler = staticmethod(
            _register_bot_update_handler)
        unregister_bot_update_handler = staticmethod(
            _unregister_bot_update_handler)
        check_inline_security = staticmethod(
            proxy.check_inline_security)

    class Utils(InlineUnit):
        generate_markup = staticmethod(proxy.generate_markup)
        _generate_markup = staticmethod(proxy.generate_markup)
        process_buttons = staticmethod(proxy.generate_markup)
        sanitise_text = staticmethod(proxy.sanitise_text)
        sanitize_text = staticmethod(proxy.sanitise_text)
        build_pagination = staticmethod(proxy.build_pagination)
        check_inline_security = staticmethod(
            proxy.check_inline_security)

    class BotPM(InlineUnit):
        set_fsm_state = staticmethod(proxy.set_fsm_state)
        get_fsm_state = staticmethod(proxy.get_fsm_state)
        ss = staticmethod(proxy.set_fsm_state)
        gs = staticmethod(proxy.get_fsm_state)

    class TokenObtainment(InlineUnit):
        """Inline-bot token obtainment is Rust-owned in RCUB."""
        async def _create_bot(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.inline.token_obtainment: inline bot token "
                "is owned by the RCUB kernel")

        _assert_token = _create_bot
        _reassert_token = _create_bot
        _dp_revoke_token = _create_bot
        _configure_inline_bot = _create_bot

        async def _check_bot(self, username, *args, **kwargs):
            return proxy.check_bot(username)

    class InlineManager(Form, Gallery, List, QueryGallery, Events,
                        Utils, BotPM, TokenObtainment):
        """Upstream InlineManager(client, db, allmodules); here
        construction returns the singleton proxy. Class-level
        registry/FSM helpers delegate to the same surface."""
        def __new__(cls, *args, **kwargs):
            return proxy

    return (Form, Gallery, List, QueryGallery, Events, Utils,
            BotPM, TokenObtainment, ListGalleryHelper, InlineManager)



# ------------------------------------------------------------------
# known elys tree facades (no silent stubs)
# ------------------------------------------------------------------

def _honest_raiser(qualified_name, reason):
    def raiser(*args, **kwargs):
        raise NotImplementedError(
            "%s is not implemented in RCUB compat (%s)"
            % (qualified_name, reason))
    return raiser


def _internal_attrs():
    async def fw_protect():
        await asyncio.sleep(random.randint(1000, 2000) / 1000)

    def restart(*args, **kwargs):
        raise NotImplementedError(
            "elys._internal.restart is not implemented in RCUB "
            "compat (kernel restart is Rust-owned; use .restart)")

    def die(*args, **kwargs):
        raise NotImplementedError(
            "elys._internal.die is not implemented in RCUB compat "
            "(kernel lifecycle is Rust-owned)")

    def print_banner(banner):
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        for candidate in (os.path.join(base, "assets", str(banner)),
                          os.path.join(base, str(banner))):
            if os.path.isfile(candidate):
                with open(candidate, encoding="utf-8") as handle:
                    print(handle.read())
                return
        print(str(banner))

    return {
        "restart": restart, "die": die, "fw_protect": fw_protect,
        "print_banner": print_banner,
        "get_startup_callback": _honest_raiser(
            "elys._internal.get_startup_callback",
            "kernel lifecycle is Rust-owned"),
    }


def _local_storage_classes():
    class LocalStorage:
        """Module source cache on disk (upstream semantics, path
        under the RCUB data dir instead of ~/.elys)."""
        MAX_FILESIZE = 1024 * 1024 * 5
        MAX_TOTALSIZE = 1024 * 1024 * 100

        def __init__(self):
            base = os.path.dirname(os.path.abspath(_DB_PATH))
            self._path = os.path.join(
                base, ".elys", "modules_cache")
            self._tracked_total_size = None
            os.makedirs(self._path, exist_ok=True)

        @property
        def _total_size(self):
            if self._tracked_total_size is None:
                self._tracked_total_size = sum(
                    entry.stat().st_size
                    for entry in os.scandir(self._path)
                    if entry.is_file())
            return self._tracked_total_size

        def _get_path(self, repo, module_name):
            import hashlib
            return os.path.join(
                self._path,
                hashlib.sha256(
                    ("%s_%s" % (repo, module_name)).encode()
                ).hexdigest() + ".py")

        def save(self, repo, module_name, module_code):
            size = len(module_code)
            if size > self.MAX_FILESIZE:
                logging.getLogger("elys._local_storage").warning(
                    "Module %s from %s is too large (%s bytes) to "
                    "save to local cache.", module_name, repo, size)
                return
            if self._total_size + size > self.MAX_TOTALSIZE:
                logging.getLogger("elys._local_storage").warning(
                    "Local storage is full, cannot save module %s "
                    "from %s.", module_name, repo)
                return
            path = self._get_path(repo, module_name)
            previous = os.path.getsize(path) \
                if os.path.isfile(path) else 0
            with open(path, "w", encoding="utf-8") as handle:
                handle.write(module_code)
            self._tracked_total_size = \
                self._total_size + size - previous

        def fetch(self, repo, module_name):
            path = self._get_path(repo, module_name)
            if os.path.isfile(path):
                with open(path, encoding="utf-8") as handle:
                    return handle.read()
            return None

    class RemoteStorage:
        def __init__(self, client=None):
            self._local_storage = LocalStorage()
            self._client = client or _CLIENT

        async def preload(self, urls):
            for url in urls:
                try:
                    await self.fetch(url)
                except Exception:
                    pass
                await asyncio.sleep(5)

        @staticmethod
        def _parse_url(url):
            domain_name = url.split("/")[2]
            if domain_name == "raw.githubusercontent.com":
                owner, repo, branch = url.split("/")[3:6]
                module_name = url.split("/")[-1].split(".")[0]
                repo = "git+%s/%s:%s" % (owner, repo, branch)
            elif domain_name == "github.com":
                owner, repo, _blob, branch = url.split("/")[3:7]
                module_name = url.split("/")[-1].split(".")[0]
                repo = "git+%s/%s:%s" % (owner, repo, branch)
            else:
                repo, module_name = url.rsplit("/", maxsplit=1)
                repo = repo.strip("/")
            return url, repo, module_name

        async def fetch(self, url, auth=None):
            url, repo, module_name = self._parse_url(url)

            def _get():
                import base64 as _b64
                import urllib.request
                headers = {"User-Agent": "RCUB"}
                if auth:
                    headers["Authorization"] = "Basic " + \
                        _b64.b64encode(auth.encode()).decode()
                request = urllib.request.Request(
                    url, headers=headers)
                with urllib.request.urlopen(
                        request, timeout=30) as response:
                    return response.read().decode(
                        "utf-8", "replace")

            try:
                text = await asyncio.to_thread(_get)
            except Exception:
                cached = self._local_storage.fetch(repo, module_name)
                if cached:
                    return cached
                raise
            self._local_storage.save(repo, module_name, text)
            return text

    return LocalStorage, RemoteStorage


def _tl_cache_classes():
    class CustomTelegramClient(type(_CLIENT)):
        """Construction returns the sidecar client singleton;
        entity/perms/full caches live on the Rust side."""
        def __new__(cls, *args, **kwargs):
            return _CLIENT

    def hashable(value):
        try:
            hash(value)
            return True
        except Exception:
            return False

    return CustomTelegramClient, hashable


def _dispatcher_class():
    class CommandDispatcher:
        """Facade: security is the shared SecurityChecker (same
        object client.dispatcher exposes)."""
        def __init__(self, modules=None, client=None, db=None):
            self._modules = modules or _ALLMODULES
            self._client = client or _CLIENT
            self.client = self._client
            self._db = db or _DB
            dispatcher = getattr(self._client, "dispatcher", None)
            security = getattr(dispatcher, "security", None)
            self.security = security or SecurityChecker(
                self._client, self._db)
            self.check_security = self.security.check
            self.raw_handlers = []
            self._ratelimit_storage_user = {}
            self._ratelimit_storage_chat = {}

        async def handle_command(self, message, *args, **kwargs):
            dispatch = getattr(self._modules, "dispatch", None)
            if dispatch is None:
                raise NotImplementedError(
                    "elys.dispatcher.handle_command is not "
                    "implemented in RCUB compat")
            return dispatch(message)

        async def handle_incoming(self, message, *args, **kwargs):
            return await self.handle_command(message, *args, **kwargs)

        async def handle_raw(self, event, *args, **kwargs):
            raise NotImplementedError(
                "elys.dispatcher.handle_raw is not implemented in "
                "RCUB compat (use @loader.raw_handler)")

    return CommandDispatcher


def _configurator_attrs():
    def tty_print(text, tty):
        print(text if tty else re.sub(
            r"\033\[[0-9;]*m", "", str(text)), flush=True)

    def tty_input(text, tty, prefix="> "):
        tty_print(text, tty)
        return input(prefix)

    return {
        "tty_print": tty_print, "tty_input": tty_input,
        "api_config": _honest_raiser(
            "elys.configurator.api_config",
            "kernel config is Rust-owned; sidecar stdin is the "
            "protocol channel"),
    }


def _qr_attrs():
    class DataOverflowError(Exception):
        pass

    class QRCode:
        def __init__(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.qr.QRCode is not implemented in RCUB compat "
                "(QR login is Rust-owned)")

    return {"QRCode": QRCode, "DataOverflowError": DataOverflowError}


def _mcub_compat_attrs():
    """MCUB modules are native in RCUB, so the elys-side adapter
    is inert: prepare() declines, diagnostics() says why."""
    async def finalize(context, module):
        raise NotImplementedError(
            "elys.mcub_compat.finalize is not implemented in RCUB "
            "compat (MCUB modules load natively)")

    async def handle_chosen_inline(inline_manager, update, query):
        return False

    return {
        "prepare": lambda module, source, modules: None,
        "finalize": finalize,
        "handle_chosen_inline": handle_chosen_inline,
        "diagnostics": lambda: {
            "native": True,
            "note": "MCUB modules load natively in RCUB; the "
                    "elys mcub_compat adapter is inert"},
    }


def _inline_tl_attrs():
    class TelethonBot:
        """Bot facade delegating to the sidecar client proxy."""
        def __init__(self, client=None):
            self.client = client or _CLIENT

        async def __call__(self, value):
            if hasattr(value, "__await__"):
                return await value
            return await self.client(value)

        def __getattr__(self, item):
            return getattr(self.client, item)

        async def get_me(self):
            return await self.client.get_me()

        async def send_message(self, chat_id, text="", **kwargs):
            return await self.client.send_message(
                chat_id, text, **kwargs)

        async def send_rich_message(self, chat_id, html=None,
                                    **kwargs):
            return await self.client.send_rich_message(
                chat_id, html=html, **kwargs)

        async def edit_rich_message(self, chat_id, message_id=None,
                                    html=None, **kwargs):
            return await self.client.edit_rich_message(
                chat_id, message_id, html=html, **kwargs)

        async def send_document(self, chat_id, document, **kwargs):
            return await self.client.send_file(
                chat_id, document, **kwargs)

        async def send_photo(self, chat_id, photo, **kwargs):
            return await self.client.send_photo(
                chat_id, photo, **kwargs)

        async def send_audio(self, chat_id, audio, **kwargs):
            return await self.client.send_audio(
                chat_id, audio, **kwargs)

        async def delete_message(self, chat_id, message_id):
            return await self.client.delete_messages(
                chat_id, [message_id])

        async def answer_inline_query(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.inline.tl.TelethonBot.answer_inline_query "
                "is not implemented in RCUB compat")

        async def edit_message_text(self, chat_id, message_id,
                                    text, **kwargs):
            return await self.client.edit_message(
                chat_id, message_id, text, **kwargs)

        async def edit_message_reply_markup(
                self, chat_id, message_id, reply_markup=None,
                **kwargs):
            return await self.client.edit_message(
                chat_id, message_id, None, buttons=reply_markup,
                **kwargs)

        async def edit_message_media(self, chat_id, message_id,
                                     media=None, **kwargs):
            return await self.client.edit_message(
                chat_id, message_id, kwargs.pop("caption", None),
                file=getattr(media, "media", media), **kwargs)

    def web_document(url, mime_type="image/jpeg", width=128,
                     height=128):
        if not url:
            return None
        return types.SimpleNamespace(
            url=url, size=0, mime_type=mime_type,
            attributes=[types.SimpleNamespace(w=width, h=height)])

    def make_button(text=None, style=None, icon=None, url=None,
                    data=None, switch_inline_query_current_chat=None,
                    switch_inline_query=None, web_app=None,
                    copy_text=None, **kwargs):
        button = {"text": text}
        if style:
            button["style"] = style
        if icon:
            button["icon"] = icon
        if url is not None:
            button["url"] = url
        elif data is not None:
            button["data"] = data
        elif switch_inline_query_current_chat is not None:
            button["switch_inline_query_current_chat"] = \
                switch_inline_query_current_chat
        elif switch_inline_query is not None:
            button["switch_inline_query"] = switch_inline_query
        elif web_app is not None:
            button["web_app"] = web_app
        elif copy_text is not None:
            button["copy"] = copy_text
        button.update(kwargs)
        return button

    return {"TelethonBot": TelethonBot, "web_document": web_document,
            "make_button": make_button}


def _attach_db_asset_methods():
    """store_asset/fetch_asset/ensure_content_channel/flush/
    update/init on the shared _DB (guarded; ataraxia compat may
    have attached its own first - same semantics, elys.forums
    keys are checked as fallback there)."""
    no_assets = type("NoAssetsChannel", (Exception,), {})
    no_content = type("NoContentChannel", (Exception,), {})

    def _channel_and_topic():
        channel_id = _DB.get("elys.forums", "channel_id", None)
        if not channel_id:
            raise no_content(
                "Tried to save asset with non-existing content "
                "channel.")
        try:
            topic_id = _DB.get("elys.forums", "forums_cache", {})[
                "elys-userbot"]["Assets"]
        except (TypeError, KeyError):
            raise no_assets(
                "Tried to save asset to non-existing asset topic.")
        return channel_id, topic_id

    async def store_asset(message):
        channel_id, topic_id = _channel_and_topic()
        if isinstance(message, Event):
            sent = await _CLIENT.send_message(
                channel_id, message, reply_to=topic_id)
        else:
            sent = await _CLIENT.send_message(
                channel_id, file=message, force_document=True,
                message_thread_id=topic_id)
        return sent.id

    async def fetch_asset(asset_id):
        channel_id, topic_id = _channel_and_topic()
        asset = await _CLIENT.get_messages(
            channel_id, reply_to=topic_id, ids=[asset_id])
        if isinstance(asset, (list, tuple)):
            return asset[0] if asset else None
        return asset

    async def ensure_content_channel():
        channel_id = _DB.get("elys.forums", "channel_id", None)
        if channel_id:
            try:
                return await _CLIENT.get_entity(channel_id)
            except Exception:
                pass
        peer, _created = await _asset_channel(
            _CLIENT, "elys-userbot", channel=True, forum=True)
        _DB.set("elys.forums", "channel_id",
                getattr(peer, "id", None) or peer)
        return peer

    async def init():
        return None

    def flush():
        save = getattr(_DB, "save", None)
        return save() if callable(save) else True

    def update(*args, **kwargs):
        items = dict(*args, **kwargs)
        for owner, values in items.items():
            if isinstance(values, dict):
                for key, value in values.items():
                    _DB.set(owner, key, value)
            else:
                _DB.set(owner, values)

    for name, func in (("store_asset", store_asset),
                       ("fetch_asset", fetch_asset),
                       ("ensure_content_channel",
                        ensure_content_channel),
                       ("init", init), ("flush", flush),
                       ("update", update)):
        if not hasattr(_DB, name):
            setattr(_DB, name, func)
    return no_assets, no_content



def register_elys_compat(shared):
    _register_top_package("elys", shared)
    loader_mod = shared["elys.loader"]
    utils_mod = shared["elys.utils"]
    inline_mod = shared["elys.inline"]
    package = sys.modules["elys"]

    # --- pointers / database ---
    pointers = _pointer_classes()
    pointers_mod = _make_module("elys.pointers", **pointers)
    no_assets, no_content = _attach_db_asset_methods()
    elys_db = _elys_database_class()
    database_mod = _make_module(
        "elys.database", Database=elys_db,
        PointerDict=PointerDict, PointerList=PointerList,
        PointerTuple=pointers["PointerTuple"],
        NestedPointerDict=pointers["NestedPointerDict"],
        NestedPointerList=pointers["NestedPointerList"],
        BaseSerializingMiddlewareDict=pointers[
            "BaseSerializingMiddlewareDict"],
        BaseSerializingMiddlewareList=pointers[
            "BaseSerializingMiddlewareList"],
        NamedTupleMiddlewareDict=pointers[
            "NamedTupleMiddlewareDict"],
        NamedTupleMiddlewareList=pointers[
            "NamedTupleMiddlewareList"],
        NoAssetsChannel=no_assets, NoContentChannel=no_content,
        db=_DB)
    loader_mod.Database = elys_db

    # --- inline subpackages: real mixin surface, not stubs ---
    (Form, Gallery, List, QueryGallery, Events, InlineUtils,
     BotPM, TokenObtainment, ListGalleryHelper,
     InlineManager) = _elys_inline_classes()
    inline_types = _make_module(
        "elys.inline.types",
        InlineCall=InlineCall, InlineMessage=InlineMessage,
        BotMessage=BotMessage, BotInlineCall=BotInlineCall,
        BotInlineMessage=BotInlineMessage,
        InlineQuery=InlineQuery, InlineUnit=InlineUnit,
        InlineResults=InlineResults,
        ElysReplyMarkup=ElysReplyMarkup)
    inline_core = _make_module(
        "elys.inline.core", InlineManager=InlineManager,
        BotUpdateType=BOT_UPDATE_TYPES, Form=Form, Gallery=Gallery,
        List=List, Events=Events, Utils=InlineUtils, BotPM=BotPM,
        TokenObtainment=TokenObtainment,
        register_bot_update_handler=_register_bot_update_handler,
        unregister_bot_update_handler=_unregister_bot_update_handler)
    inline_form = _make_module(
        "elys.inline.form", Form=Form, InlineMessage=InlineMessage,
        InlineUnit=InlineUnit, ElysReplyMarkup=ElysReplyMarkup)
    inline_gallery = _make_module(
        "elys.inline.gallery", Gallery=Gallery,
        ListGalleryHelper=ListGalleryHelper,
        InlineMessage=InlineMessage,
        InlineUnit=InlineUnit, ElysReplyMarkup=ElysReplyMarkup)
    inline_list = _make_module(
        "elys.inline.list", List=List, InlineMessage=InlineMessage,
        InlineUnit=InlineUnit, ElysReplyMarkup=ElysReplyMarkup)
    inline_events = _make_module(
        "elys.inline.events", Events=Events, InlineCall=InlineCall,
        BotInlineCall=BotInlineCall, InlineQuery=InlineQuery,
        InlineUnit=InlineUnit)
    inline_query_gallery = _make_module(
        "elys.inline.query_gallery", QueryGallery=QueryGallery,
        Gallery=Gallery)
    inline_utils = _make_module(
        "elys.inline.utils", **{**_UTILS_ATTRS,
        "Utils": InlineUtils,
        "generate_markup": _INLINE.generate_markup,
        "process_buttons": _INLINE.generate_markup,
        "sanitise_text": _INLINE.sanitise_text,
        "build_pagination": _INLINE.build_pagination,
        "check_inline_security": _INLINE.check_inline_security,
        "InlineCall": InlineCall, "InlineUnit": InlineUnit,
        "ElysReplyMarkup": ElysReplyMarkup})
    inline_bot_pm = _make_module(
        "elys.inline.bot_pm", BotPM=BotPM, InlineUnit=InlineUnit)
    inline_token = _make_module(
        "elys.inline.token_obtainment",
        TokenObtainment=TokenObtainment, InlineUnit=InlineUnit)
    inline_tl = _make_module(
        "elys.inline.tl", **_inline_tl_attrs())
    inline_screens = _make_module(
        "elys.inline.screens", Screen=Screen,
        InlineCall=InlineCall, InlineMessage=InlineMessage)
    inline_manager = _make_module(
        "elys.inline.manager", InlineManager=InlineManager,
        Form=Form, Gallery=Gallery, List=List, Events=Events,
        Utils=InlineUtils, BotPM=BotPM)
    for name, mod in (("types", inline_types), ("core", inline_core),
                      ("form", inline_form),
                      ("gallery", inline_gallery),
                      ("list", inline_list), ("events", inline_events),
                      ("query_gallery", inline_query_gallery),
                      ("utils", inline_utils),
                      ("bot_pm", inline_bot_pm),
                      ("token_obtainment", inline_token),
                      ("tl", inline_tl), ("screens", inline_screens),
                      ("manager", inline_manager)):
        setattr(inline_mod, name, mod)
    inline_mod.InlineManager = InlineManager
    inline_mod.Form = Form
    inline_mod.Gallery = Gallery
    inline_mod.List = List
    inline_mod.Events = Events
    inline_mod.BotPM = BotPM
    inline_mod.register_bot_update_handler = \
        _register_bot_update_handler
    inline_mod.unregister_bot_update_handler = \
        _unregister_bot_update_handler
    loader_mod.InlineManager = InlineManager

    # --- utils submodules (elys/utils/*.py __all__ subsets) ---
    utils_sub = {}
    for sub, names in _UTILS_SUBMODULES.items():
        attrs = {n: _UTILS_ATTRS[n] for n in names
                 if n in _UTILS_ATTRS}
        if sub == "elys":
            attrs["version"] = ELYS_VERSION
            attrs["get_version_raw"] = lambda: ".".join(
                map(str, ELYS_VERSION))
        if sub == "rich":
            attrs["rich_message_to_html"] = _rich_message_to_html
            attrs["install_rich_message_support"] = \
                lambda *a, **k: True
        mod = _make_module("elys.utils." + sub, **attrs)
        utils_sub[sub] = mod
        setattr(utils_mod, sub, mod)
    utils_mod.rich_message_to_html = _rich_message_to_html
    utils_mod.get_version_raw = lambda: ".".join(map(str, ELYS_VERSION))

    # --- emojis / log / libraries / modules ---
    emojis_attrs = _elys_emojis_attrs()
    emojis_mod = _make_module("elys.emojis", **emojis_attrs)
    log_mod = _make_module(
        "elys.log", ElysException=_ElysException,
        TelegramLogsHandler=_ElysTelegramLogsHandler,
        getlines=_elys_getlines, override_text=_elys_override_text,
        init=_elys_log_init,
        logger=logging.getLogger("elys.log"))
    libraries_mod = _make_module("elys.libraries", package=True)
    modules_mod = _make_module(
        "elys.modules", package=True, allmodules=_ALLMODULES,
        modules=_ALLMODULES.modules, lookup=_ALLMODULES.lookup)

    # --- known tree: real facades / honest raisers ---
    internal_mod = _make_module(
        "elys._internal", **_internal_attrs())
    LocalStorage, RemoteStorage = _local_storage_classes()
    local_storage_mod = _make_module(
        "elys._local_storage", LocalStorage=LocalStorage,
        RemoteStorage=RemoteStorage,
        MAX_FILESIZE=LocalStorage.MAX_FILESIZE,
        MAX_TOTALSIZE=LocalStorage.MAX_TOTALSIZE)
    client_cls, hashable = _tl_cache_classes()
    tl_cache_mod = _make_module(
        "elys.tl_cache", CustomTelegramClient=client_cls,
        hashable=hashable, client=_CLIENT)
    dispatcher_mod = _make_module(
        "elys.dispatcher", CommandDispatcher=_dispatcher_class())
    configurator_mod = _make_module(
        "elys.configurator", **_configurator_attrs())
    qr_mod = _make_module("elys.qr", **_qr_attrs())
    secure_mod = _make_module("elys.secure", package=True)
    secure_customtl = _make_module(
        "elys.secure.customtl",
        MTProtoState=_honest_raiser(
            "elys.secure.customtl.MTProtoState",
            "MTProto transport is Rust-owned"),
        ConnectionTcpFull=_honest_raiser(
            "elys.secure.customtl.ConnectionTcpFull",
            "MTProto transport is Rust-owned"))
    secure_patcher = _make_module(
        "elys.secure.patcher",
        patch=_honest_raiser(
            "elys.secure.patcher.patch",
            "MTProto transport is Rust-owned"))
    secure_mod.customtl = secure_customtl
    secure_mod.patcher = secure_patcher
    mcub_compat_mod = _make_module(
        "elys.mcub_compat", package=True, **_mcub_compat_attrs())
    types_mod = sys.modules["elys.types"]
    _types_mod = _make_module(
        "elys._types",
        **{key: value for key, value in vars(types_mod).items()
           if not key.startswith("__")})
    langpacks_mod = _make_module("elys.langpacks", package=True)

    # --- translations identity (upstream aliases/fmt) ---
    translations_mod = sys.modules["elys.translations"]
    translations_mod.SUPPORTED_LANGUAGES = {
        "en": "🇬🇧 English", "ru": "🇷🇺 Русский",
        "uk": "🇺🇦 Український", "de": "🇩🇪 Deutsch",
        "ja": "🇯🇵 日本語"}
    translations_mod.LANGUAGE_ALIASES = {"ua": "uk", "jp": "ja"}
    translations_mod.LANGUAGE_COMPAT_ALIASES = {
        "uk": ("ua",), "ja": ("jp",)}
    translations_mod.MEME_LANGUAGES = {
        "leet": "🏴‍☠️ 1337", "uwu": "🏴‍☠️ UwU",
        "tiktok": "🏴‍☠️ TikTokKid", "neofit": "🏴‍☠️ Neofit",
        "lust": "🫠 Похоть"}

    def _normalize_language_elys(language):
        return translations_mod.LANGUAGE_ALIASES.get(
            language, language)

    def _normalize_language_token(language):
        return language if _UTILS_ATTRS["check_url"](language) \
            else _normalize_language_elys(language)

    def _iter_language_codes(language):
        if _UTILS_ATTRS["check_url"](language):
            yield language
            return
        language = _normalize_language_elys(language)
        yield language
        yield from translations_mod.LANGUAGE_COMPAT_ALIASES.get(
            language, ())

    def _get_language_pack_path(language):
        base = pathlib.Path(os.path.dirname(
            os.path.abspath(_DB_PATH))) / "langpacks"
        for code in _iter_language_codes(language):
            for suffix in (".json", ".yml"):
                path = base / (code + suffix)
                if path.exists():
                    return path
        return None

    def _fmt(text, kwargs=None, **extra):
        values = dict(kwargs or {})
        values.update(extra)
        result = str(text)
        for key, value in values.items():
            if "{%s}" % key in result:
                result = result.replace(
                    "{%s}" % key, str(value))
        return emojis_attrs["render_emojis"](result)

    translations_mod.normalize_language = _normalize_language_elys
    translations_mod.normalize_language_token = \
        _normalize_language_token
    translations_mod.iter_language_codes = _iter_language_codes
    translations_mod.get_language_pack_path = \
        _get_language_pack_path
    translations_mod.fmt = _fmt

    # --- version / main identity ---
    version_mod = sys.modules["elys.version"]
    version_mod.__version__ = ELYS_VERSION
    version_mod.version = ELYS_VERSION
    version_mod.branch = "master"
    version_mod.get_branch = lambda: "master"
    version_mod.NO_GIT = True
    main_mod = sys.modules["elys.main"]
    base_dir = os.path.dirname(os.path.abspath(_DB_PATH))
    main_mod.BASE_DIR = base_dir
    main_mod.BASE_PATH = pathlib.Path(base_dir)
    main_mod.CONFIG_PATH = pathlib.Path(base_dir) / "config.json"
    main_mod.SESSIONS_DIR = os.path.join(base_dir, "sessions")
    main_mod.LATIN_MOCK = [
        "Amor", "Arbor", "Astra", "Aurum", "Bellum", "Caelum",
        "Calor", "Candor", "Carpe", "Celer", "Certo", "Cibus",
        "Civis", "Clemens", "Coetus", "Cogito", "Conexus",
        "Consilium", "Cresco", "Cura", "Cursus", "Decus",
        "Deus", "Dies", "Digitus", "Discipulus", "Dominus",
        "Donum", "Dulcis", "Durus", "Elementum", "Emendo",
        "Ensis", "Equus", "Espero", "Fidelis", "Fides",
        "Finis", "Flamma", "Flos", "Fortis", "Frater", "Fuga",
        "Fulgeo", "Genius", "Gloria", "Gratia", "Gravis",
        "Habitus", "Honor", "Hora", "Ignis", "Imago",
        "Imperium", "Inceptum", "Infinitus", "Ingenium",
        "Initium", "Intra", "Iunctus", "Iustitia", "Labor",
        "Laurus", "Lectus", "Legio", "Liberi", "Libertas",
        "Lumen", "Lux", "Magister", "Magnus", "Manus",
        "Memoria", "Mens", "Mors", "Mundo", "Natura",
        "Nexus", "Nobilis", "Nomen", "Novus", "Nox",
        "Oculus", "Omnis", "Opus", "Orbis", "Ordo", "Os",
        "Pax", "Perpetuus", "Persona", "Petra", "Pietas",
    ]
    main_mod.__version__ = ELYS_VERSION

    class SuperList(list):
        pass

    class InteractiveAuthRequired(Exception):
        pass

    main_mod.SuperList = SuperList
    main_mod.InteractiveAuthRequired = InteractiveAuthRequired
    main_mod.parse_arguments = lambda: {}
    main_mod.arguments = {}
    main_mod.clients = [_CLIENT]
    main_mod.sessions = []
    elys_ns = getattr(main_mod, "elys", None)
    if elys_ns is not None:
        elys_ns.clients = [_CLIENT]
        elys_ns.sessions = []
        if not hasattr(elys_ns, "arguments"):
            elys_ns.arguments = {}
    package.__version__ = ELYS_VERSION
    for name, mod in (("database", database_mod),
                      ("emojis", emojis_mod),
                      ("pointers", pointers_mod), ("log", log_mod),
                      ("libraries", libraries_mod),
                      ("modules", modules_mod),
                      ("_internal", internal_mod),
                      ("_local_storage", local_storage_mod),
                      ("_types", _types_mod),
                      ("tl_cache", tl_cache_mod),
                      ("dispatcher", dispatcher_mod),
                      ("configurator", configurator_mod),
                      ("qr", qr_mod), ("secure", secure_mod),
                      ("mcub_compat", mcub_compat_mod),
                      ("langpacks", langpacks_mod)):
        setattr(package, name, mod)

    # --- relative-import mirrors: rcub_modules.* is where
    # `from .. import X` / `from ..inline.form import Form` land.
    # mcub compat (loaded after elys) re-registers the generic
    # loader/utils/security/validators/types/inline/translations/
    # main/version names, so only mirror the elys-only ones it
    # does not overwrite. Same module objects, not copies. ---
    mirrors = {
        "rcub_modules.database": database_mod,
        "rcub_modules.emojis": emojis_mod,
        "rcub_modules.pointers": pointers_mod,
        "rcub_modules.log": log_mod,
        "rcub_modules.libraries": libraries_mod,
        "rcub_modules.modules": modules_mod,
        "rcub_modules._internal": internal_mod,
        "rcub_modules._local_storage": local_storage_mod,
        "rcub_modules._types": _types_mod,
        "rcub_modules.tl_cache": tl_cache_mod,
        "rcub_modules.dispatcher": dispatcher_mod,
        "rcub_modules.configurator": configurator_mod,
        "rcub_modules.qr": qr_mod,
        "rcub_modules.secure": secure_mod,
        "rcub_modules.secure.customtl": secure_customtl,
        "rcub_modules.secure.patcher": secure_patcher,
        "rcub_modules.mcub_compat": mcub_compat_mod,
        "rcub_modules.langpacks": langpacks_mod,
        "rcub_modules.inline.core": inline_core,
        "rcub_modules.inline.form": inline_form,
        "rcub_modules.inline.gallery": inline_gallery,
        "rcub_modules.inline.list": inline_list,
        "rcub_modules.inline.events": inline_events,
        "rcub_modules.inline.query_gallery": inline_query_gallery,
        "rcub_modules.inline.utils": inline_utils,
        "rcub_modules.inline.bot_pm": inline_bot_pm,
        "rcub_modules.inline.token_obtainment": inline_token,
        "rcub_modules.inline.tl": inline_tl,
        "rcub_modules.inline.screens": inline_screens,
        "rcub_modules.inline.manager": inline_manager,
    }
    for sub, mod in utils_sub.items():
        mirrors["rcub_modules.utils." + sub] = mod
    for name, mod in mirrors.items():
        sys.modules[name] = mod
        parent_name, _, child = name.rpartition(".")
        parent = sys.modules.get(parent_name)
        if parent is not None:
            setattr(parent, child, mod)
    shared["elys.database"] = database_mod
    shared["elys.inline.types"] = inline_types
    shared["elys.emojis"] = emojis_mod
    shared["elys.pointers"] = pointers_mod
    shared["elys.log"] = log_mod
