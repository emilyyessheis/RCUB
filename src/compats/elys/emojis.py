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
