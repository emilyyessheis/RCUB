class Hotaru(ModuleBase):
    name = "Hotaru"
    version = "1.1.0"
    author = "@emyshot"
    dependencies: list[str] = []
    description = {
        "ru": "Hotaru в MCUB: .hmod/.hkernel, Capability Consent, ядра, .hbk бэкапы",
        "en": "Hotaru port for MCUB",
    }

    config = ModuleConfig(
        Group("Hotaru", [
            ConfigValue("kernel_mode", "photo",
                        description="Ядро маршрутизации: photo/xray/router/compat",
                        validator=Choice(choices=list(KERNEL_MODES))),
            ConfigValue("backup_password", "",
                        description="Пароль .hbk бэкапов (скрыт)",
                        validator=Secret()),
            ConfigValue("enabled", True, description="Включить Hotaru",
                        validator=Boolean()),
        ], description="Hotaru compat", key="hotaru_settings", button_text="Hotaru"),
    )

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        self._me_id: Any = None
        self._modules: dict[str, dict[str, Any]] = {}
        self._pending: dict[str, dict[str, Any]] = {}
        self._chat_locks: dict[int, asyncio.Lock] = {}
        self._router_counter = 0
        self._seen: dict[tuple[Any, Any], float] = {}
        self._kernel_backup: str | None = None
        self._task_jobs: dict[str, list[asyncio.Task]] = {}
        self._ext_queues: dict[tuple[str, str], list] = {}
        self._cooldowns: dict[tuple, collections.deque] = {}
        self._lifecycle: dict[str, list] = {}
        self._migrated: set[str] = set()

    async def on_load(self) -> None:
        await super().on_load()
        try:
            self.kernel.store_module_config_schema(self.name, self.config)
        except Exception:
            pass
        if self._me_id is None:
            # Owner id is already known to the loader; a get_me RPC
            # here was a network roundtrip inside Modules startup.
            raw = os.environ.get("RCUB_OWNER_ID") or ""
            self._me_id = int(raw) if raw.isdigit() else None
        if self._me_id is None:
            try:
                me = await self.client.get_me()
                self._me_id = getattr(me, "id", None)
            except Exception:
                pass
        await self._load_registry()
        for module_id in list(self._modules):
            self._start_tasks(module_id)
        self.log.info("Hotaru loaded, modules=%d", len(self._modules))

    # ------------------------------------------------------------ helpers
    def _p(self) -> str:
        try:
            prefix = self.get_prefix()
        except Exception:
            prefix = None
        if prefix and len(str(prefix)) <= 3 and " " not in str(prefix):
            return str(prefix)
        try:
            prefix = self.kernel.config.get("command_prefix")
        except Exception:
            prefix = None
        return str(prefix) if prefix else "."

    def _is_owner(self, event: Any) -> bool:
        msg = getattr(event, "message", event)
        if bool(getattr(msg, "out", False)):
            return True
        sender = getattr(event, "sender_id", None) or getattr(msg, "sender_id", None)
        return self._me_id is not None and sender == self._me_id

    def _home(self) -> Path:
        path = Path.home() / "HotaruMCUB"  # legacy data dir, keep registry
        path.mkdir(parents=True, exist_ok=True)
        return path

    def _module_brief(self, module_id: str) -> dict:
        entry = self._modules.get(module_id) or {}
        manifest = entry.get("manifest") or {}
        digest = ""
        module_dir = self._home() / "modules" / module_id
        if module_dir.is_dir():
            hasher = hashlib.sha256()
            for path in sorted(module_dir.rglob("*")):
                if path.is_file() and "files" not in path.parts \
                        and "workspace" not in path.parts:
                    hasher.update(str(
                        path.relative_to(module_dir)).encode())
                    hasher.update(path.read_bytes())
            digest = hasher.hexdigest()
        return {"module_id": module_id,
                "name": manifest.get("name"),
                "version": manifest.get("version"),
                "enabled": bool(entry.get("enabled")),
                "capabilities": list(
                    manifest.get("capabilities") or []),
                "commands": list(manifest.get("commands") or []),
                "digest": digest}

    def _hotaru_service(self, name: str):
        """(provider_id, func) for @service handlers, or None."""
        for module_id, entry in self._modules.items():
            if not entry.get("enabled"):
                continue
            try:
                handlers = self._load_module_code(module_id)
            except Exception:
                continue
            func = (handlers.get("__services__") or {}).get(
                str(name))
            if func is not None:
                return module_id, func
        return None

    async def _deliver(self, event: Any, text: str, reply: bool, **kwargs):
        if event is None:
            raise RuntimeError("ctx без сообщения: task/publish")
        file = kwargs.pop("file", None)
        buttons = kwargs.pop("buttons", None)
        send_new = bool(kwargs.pop("send_new", False))
        kwargs.pop("rich", None)
        kwargs.pop("output", None)
        _pm = kwargs.pop("parse_mode", "html")
        parse_mode = str(_pm).lower() if _pm is not None else None
        as_html = parse_mode in ("html", "rich")
        _reply_to = kwargs.pop("reply_to", None)
        if _reply_to is None and reply:
            _reply_to = getattr(event, "id", None)
        if file is not None:
            # file errors surface; never silently drop the file
            return await self.client.send_file(
                event.chat_id, file, caption=text,
                reply_to=_reply_to, buttons=buttons,
                parse_mode=parse_mode, **kwargs)
        try:
            if send_new:
                return await self.client.send_message(
                    event.chat_id, text,
                    parse_mode=parse_mode, buttons=buttons,
                    reply_to=_reply_to, **kwargs)
            if reply:
                return await self.reply(
                    event, text, as_html=as_html, buttons=buttons,
                    **kwargs)
            return await self.edit(
                event, text, as_html=as_html, buttons=buttons,
                **kwargs)
        except Exception:
            if reply or send_new:
                raise
            return await self.client.send_message(
                event.chat_id, text, parse_mode=parse_mode,
                buttons=buttons, **kwargs)

    def _rich_button(self, label: str, callback: Any, args: tuple = (),
                     style: str = "link") -> str:
        try:
            return self.Button.rich.inline(
                label, callback, args=args, ttl=900,
                allow_user=self._me_id, allow_ttl=900,
                style=style, html_tag=True)
        except Exception:
            return f"<tg-badge>{html.escape(label)}</tg-badge>"

    async def _show_form(self, event: Any, text: str) -> None:
        try:
            success, _msg = await self.subinline.rich_form(
                event.chat_id, text, ttl=900,
                reply_to=getattr(getattr(event, "message", None), "id", None))
        except Exception:
            success = False
        if success:
            try:
                await event.delete()
            except Exception:
                pass
        else:
            await self.edit(event, text, as_html=True)

    async def _cb_answer(self, call: Any, text: str = "") -> None:
        try:
            await call.answer(text)
        except Exception:
            pass

    async def _refresh(self, call: Any, text: str) -> None:
        try:
            await call.edit_rich(html=text)
        except Exception as exc:
            if "not modified" not in str(exc).lower():
                self.log.warning("Hotaru refresh failed: %s", exc)

    # ------------------------------------------------------------ registry/state
    async def _load_registry(self) -> None:
        try:
            raw = await self.db.db_get(self.name, "registry")
            self._modules = json.loads(raw) if raw else {}
        except Exception:
            self._modules = {}

    async def _save_registry(self) -> None:
        await self.db.db_set(self.name, "registry",
                             json.dumps(self._modules, ensure_ascii=False))

    @staticmethod
    def _db_key(prefix: str, module_id: str) -> str:
        # Plain truncation collided ids sharing a 58-char prefix
        # (manifest ids may be 64 chars); hash the full id instead.
        key = f"{prefix}{module_id}"
        if len(key) <= 64:
            return key
        digest = hashlib.sha256(module_id.encode()).hexdigest()[:12]
        return f"{prefix}{module_id[:64 - len(prefix) - 13]}~{digest}"

    async def _db_get_module(self, prefix: str, module_id: str):
        raw = await self.db.db_get(self.name,
                                   self._db_key(prefix, module_id))
        if not raw and len(f"{prefix}{module_id}") > 64:
            # Pre-hash builds stored long ids under the truncated key.
            raw = await self.db.db_get(
                self.name, f"{prefix}{module_id}"[:64])
        return raw

    async def _state_all(self, module_id: str) -> dict[str, Any]:
        raw = await self._db_get_module("state_", module_id)
        return json.loads(raw) if raw else {}

    async def _state_save(self, module_id: str, data: dict) -> None:
        await self.db.db_set(self.name,
                             self._db_key("state_", module_id),
                             json.dumps(data, ensure_ascii=False))

    # ------------------------------------------------------------ install
    def _unpack_bundle(self, data: bytes):
        """SDK-пакет TAR.ZST/TAR.GZ/ZIP -> (манифест, исходники,
        все файлы пакета {путь: bytes}).

        Whole package is preserved: assets/, locales/,
        migrations/, wheels/, hotaru.toml/hotaru.lock are kept,
        not just .py. Paths go through _safe_package_path
        (upstream bundle rules for SDK packages), symlinks and
        reserved names are rejected, code/meta/total limits
        enforced."""
        files: dict[str, bytes] = {}

        def _add(name, blob):
            if name.endswith("/"):
                return
            files[name] = blob
            if len(files) > MAX_FILES:
                raise ValueError("слишком много файлов в пакете")
            if len(blob) > MAX_PACKAGE_FILE:
                raise ValueError("файл в пакете слишком большой: "
                                 + name)
            if sum(len(v) for v in files.values()) \
                    > MAX_PACKAGE_TOTAL:
                raise ValueError("пакет слишком большой в распаковке")

        if data[:4] == b"PK\x03\x04":
            import zipfile
            with zipfile.ZipFile(io.BytesIO(data)) as zf:
                for info in zf.infolist():
                    if info.is_dir():
                        continue
                    # unix symlink entries carry S_IFLNK in the
                    # high external_attr bits
                    if (info.external_attr >> 16) & 0o170000 \
                            == 0o120000:
                        raise ValueError(
                            "symlink в пакете: " + info.filename)
                    _add(info.filename, zf.read(info.filename))
        else:
            raw = data
            if data[:4] == b"\x28\xb5\x2f\xfd":  # zstd magic
                try:
                    import zstandard
                except Exception:
                    raise ValueError(
                        "TAR.ZST: нужен пакет zstandard "
                        "(pip install zstandard), либо переупакуй "
                        "в .tar.gz/.zip")
                raw = zstandard.ZstdDecompressor().decompress(
                    data, max_output_size=MAX_PACKAGE_TOTAL)
            import tarfile
            with tarfile.open(fileobj=io.BytesIO(raw)) as tf:
                for member in tf.getmembers():
                    if member.issym() or member.islnk():
                        raise ValueError(
                            "link в пакете: " + member.name)
                    if not member.isfile():
                        continue
                    extracted = tf.extractfile(member)
                    if extracted:
                        _add(member.name, extracted.read())
        # strip a single wrapping top folder (repo tarballs)
        tops = {name.split("/")[0] for name in files}
        if len(tops) == 1 and not any(
                name.rsplit("/", 1)[-1] in (
                    "hotaru.toml", "manifest.json", "hotaru.json")
                and "/" not in name for name in files):
            top = next(iter(tops)) + "/"
            if any(name.startswith(top) and name[len(top):]
                   .rsplit("/", 1)[-1] in (
                       "hotaru.toml", "manifest.json")
                   for name in files):
                files = {name[len(top):]: blob
                         for name, blob in files.items()
                         if name.startswith(top)}
        manifest = None
        sdk_package = any(name.rsplit("/", 1)[-1] == "hotaru.toml"
                          for name in files)
        for name, blob in files.items():
            base = name.rsplit("/", 1)[-1]
            if base == "hotaru.toml":
                manifest = parse_hotaru_toml(
                    blob.decode("utf-8", "replace"))
            elif base in ("manifest.json", "hotaru.json") \
                    and manifest is None:
                manifest = build_manifest(json.loads(blob.decode()))
        if manifest is None:
            raise ValueError("в пакете нет hotaru.toml/manifest.json")
        seen = set()
        code_size = meta_size = 0
        clean: dict[str, bytes] = {}
        for name, blob in files.items():
            safe = _safe_package_path(name, sdk=sdk_package)
            if safe.casefold() in seen:
                raise ValueError("дубль пути в пакете: " + safe)
            seen.add(safe.casefold())
            if safe.startswith(("src/", "migrations/")) \
                    or safe.endswith(".py"):
                code_size += len(blob)
            elif not safe.startswith(("assets/", "wheels/")):
                meta_size += len(blob)
            clean[safe] = blob
        if code_size > MAX_PACKAGE_CODE:
            raise ValueError("код пакета больше лимита 64 МиБ")
        if meta_size > MAX_PACKAGE_META:
            raise ValueError("метаданные пакета больше лимита 8 МиБ")
        sources = {n: b.decode("utf-8", "replace")
                   for n, b in clean.items() if n.endswith(".py")
                   and not n.startswith("migrations/")}
        if not sources:
            raise ValueError("в пакете нет .py файлов")
        return manifest, sources, clean

    def _install_requires(self, manifest: dict) -> None:
        """Manifest requires -> pip via the sidecar installer.

        Bundled wheels/ in the package are preferred: a
        requirement satisfied by a bundled wheel is NOT pip
        installed (wheels are put on sys.path at load instead).
        Reserved names (hotaru/hotaru_sdk/relay/goygram/...)
        are refused. Anything actually pip-installed goes into
        the shared sidecar environment — recorded on the
        manifest entry and warned about in the consent form;
        there is no per-module venv in RCUB."""
        requires = [str(r) for r in manifest.get("requires") or []]
        if not requires:
            return
        module_dir = self._home() / "modules" / manifest["id"]
        wheel_names = {
            re.split(r"[-_]", path.name)[0].lower().replace("_", "-")
            for path in (module_dir / "wheels").glob("*.whl")} \
            if (module_dir / "wheels").is_dir() else set()
        todo = []
        for req in requires:
            name = re.split(r"[<>=!~\[; ]", req)[0].strip().lower() \
                .replace("_", "-")
            if name.replace("-", "_") in RESERVED_PACKAGE_NAMES:
                self.log.warning(
                    "Hotaru %s: reserved dependency refused: %s",
                    manifest["id"], req)
                continue
            if name in wheel_names:
                continue
            todo.append(req)
        if not todo:
            return
        installer = globals().get("_rcub_install_packages")
        if callable(installer):
            try:
                installer(todo)
                entry = self._modules.get(manifest["id"])
                if entry is not None:
                    entry["pip_installed"] = sorted(set(
                        entry.get("pip_installed") or []) | set(todo))
                self.log.warning(
                    "Hotaru %s: pip-installed into shared sidecar: "
                    "%s", manifest["id"], ", ".join(todo))
            except Exception as exc:
                self.log.warning(
                    "Hotaru %s: pip install failed: %s",
                    manifest["id"], exc)

    def _consent_form(self, token: str, manifest: dict,
                      violations: list[str]) -> str:
        caps = "".join(
            f"<tr><td valign=\"middle\">{html.escape(c)}</td>"
            f"<td valign=\"middle\">{html.escape(CAPABILITIES[c])}</td></tr>"
            for c in manifest["capabilities"]) or \
            "<tr><td>—</td><td>прав не запрошено</td></tr>"
        warn = ""
        if violations:
            warn = ("<blockquote>⚠️ Код просит больше, чем манифест: "
                    + html.escape("; ".join(violations))
                    + ". Установка заблокирована (fail-closed).</blockquote>")
        confirm = self._rich_button("Подтвердить", self._cb_install_confirm,
                                    (token,), "success")
        cancel = self._rich_button("Отмена", self._cb_install_cancel,
                                   (token,), "danger")
        return (
            f"<p>🔥 <b>Hotaru · Capability Consent</b></p><hr/>"
            f"<p><b>{html.escape(manifest['name'])}</b> "
            f"<code>{html.escape(manifest['id'])}</code> · "
            f"v{html.escape(manifest['version'])}"
            + (f" · {html.escape(manifest['developer'])}"
               if manifest["developer"] else "")
            + f"<br/>Команды: "
            + ", ".join(f"<code>{self._p()}{html.escape(c)}</code>"
                        for c in manifest["commands"])
            + (f"<br/>pip-зависимости: "
               + ", ".join(f"<code>{html.escape(str(r))}</code>"
                           for r in manifest.get("requires") or [])
               if manifest.get("requires") else "")
            + "</p>"
            + f"<table bordered compact><tr><th>Право</th><th>Что даёт</th></tr>"
            f"{caps}</table>{warn}"
            f"<blockquote>⚠️ .hmod — обычный Python-код с твоими правами, "
            f"как .py модуль. Песочницы (namespace/seccomp, как в "
            f"апстримном Hotaru) в RCUB НЕТ: capability — "
            f"информирование и проверка известных обходов, не "
            f"изоляция; обфусцированный код может обойти "
            f"AST-проверку.</blockquote>"
            + ("<blockquote>⚠️ shell: команды выполняются на хосте "
               "с твоими правами, без jail и без запрета сети; "
               "ограничены только cwd (workspace модуля) и "
               "окружение (секреты RCUB не наследуются).</"
               "blockquote>"
               if "shell" in manifest["capabilities"] else "")
            + ("<blockquote>⚠️ pip-зависимости встанут в общий "
               "sidecar RCUB, не в изолированное окружение "
               "модуля.</blockquote>"
               if manifest.get("requires") else "")
            + f"<tg-button-row align=\"left\">{confirm}{cancel}</tg-button-row>")

    async def _stage_install(self, event: Any, data: bytes,
                             file_name: str) -> None:
        if not data:
            # Empty download, not an empty module: say so instead of
            # feeding b"" to the manifest parser («пустой модуль»).
            await self.edit(
                event,
                f"❌ Файл {html.escape(file_name)} пустой (0 байт) — "
                "скачивание не дало данных, манифест не читал. "
                "Перешли файл заново и повтори установку.",
                as_html=True)
            return
        if len(data) > MAX_HMOD_BYTES:
            await self.edit(event, "Файл больше лимита 512 МБ", as_html=True)
            return
        try:
            if file_name.endswith((".hmod", ".py")) and \
                    data[:4] not in (b"PK\x03\x04", b"\x28\xb5\x2f\xfd") and \
                    not data[:2] == b"\x1f\x8b":
                source = data.decode("utf-8")
                manifest = parse_classic_manifest(source)
                sources = {"main.py": source}
                package_files = {"main.py": data}
            else:
                manifest, sources, package_files = \
                    self._unpack_bundle(data)
        except Exception as exc:
            await self.edit(event, f"❌ Манифест: {html.escape(str(exc)[:500])}",
                            as_html=True)
            return
        violations: list[str] = []
        for source in sources.values():
            violations += check_imports(source, manifest["capabilities"])
        sig_state = verify_signature(manifest, sources)
        if sig_state == "bad":
            violations.append("подпись пакета не совпадает (signature)")
        token = secrets.token_hex(8)
        self._pending[token] = {
            "manifest": manifest, "sources": sources,
            "files": package_files, "signature": sig_state,
            "violations": sorted(set(violations)),
            "created": time.time(),
        }
        await self._show_form(
            event, self._consent_form(token, manifest,
                                      sorted(set(violations))))

    async def _cb_install_confirm(self, call: Any, token: str) -> None:
        await self._cb_answer(call, "Устанавливаю…")
        pending = self._pending.pop(token, None)
        if not pending:
            await self._refresh(call, "<p>Запрос устарел, установи заново.</p>")
            return
        if pending["violations"]:
            await self._refresh(
                call, "<p>❌ Заблокировано: код просит права сверх манифеста.</p>")
            return
        manifest = pending["manifest"]
        module_dir = self._home() / "modules" / manifest["id"]
        module_dir.mkdir(parents=True, exist_ok=True)
        for name, blob in (pending.get("files") or {}).items():
            try:
                safe = _safe_package_path(
                    name, sdk=any(
                        n.rsplit("/", 1)[-1] == "hotaru.toml"
                        for n in pending.get("files") or {}))
            except ValueError:
                continue
            target = module_dir / safe
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(blob)
        await asyncio.to_thread(self._install_requires, manifest)
        self._modules[manifest["id"]] = {
            "manifest": manifest, "enabled": True,
            "installed": int(time.time()),
        }
        await self._save_registry()
        try:
            await self._apply_migrations(manifest)
        except Exception as exc:
            self.log.warning("Hotaru migrations %s: %s",
                             manifest["id"], exc)
        self._migrated.add(manifest["id"])
        self._start_tasks(manifest["id"])
        _sync = getattr(self, "_rcub_sync_hotaru_module", None)
        if _sync:
            _sync(manifest, True)
        await self._refresh(
            call,
            f"<p>✅ <b>{html.escape(manifest['name'])}</b> установлен. "
            f"Команды: " + ", ".join(
                f"<code>{self._p()}{html.escape(c)}</code>"
                for c in manifest["commands"]) + "</p>")

    async def _cb_install_cancel(self, call: Any, token: str) -> None:
        await self._cb_answer(call, "Отменено")
        self._pending.pop(token, None)
        await self._refresh(call, "<p>Установка отменена.</p>")

    # ------------------------------------------------------------ runtime
    def _load_module_code(self, module_id: str) -> dict[str, Any]:
        entry = self._modules[module_id]
        _cache = getattr(self, "_code_cache", None)
        if _cache is None:
            _cache = self._code_cache = {}
        _dir0 = self._home() / "modules" / module_id
        _stamp = tuple(sorted(
            (str(q.relative_to(_dir0)), q.stat().st_mtime_ns,
             q.stat().st_size)
            for q in _dir0.rglob("*.py")
            if "files" not in q.parts
            and "workspace" not in q.parts
            and "migrations" not in q.parts)) if _dir0.is_dir() else ()
        if _cache.get(module_id, (None,))[0] == _stamp:
            return _cache[module_id][1]
        manifest = entry["manifest"]
        if not entry.get("_requires_installed"):
            entry["_requires_installed"] = True
            self._install_requires(manifest)
        module_dir = _dir0
        # bundled wheels importable without pip (zipimport)
        wheels_dir = module_dir / "wheels"
        if wheels_dir.is_dir():
            for wheel in sorted(wheels_dir.glob("*.whl")):
                if str(wheel) not in sys.path:
                    sys.path.insert(0, str(wheel))
        namespace: dict[str, Any] = {
            "__name__": f"hotaru_{module_id}",
            "__package__": f"hotaru_{module_id}",
            "__file__": str(module_dir / "main.py"),
            "__path__": [str(module_dir), str(module_dir / "src")]}
        if "hotaru_sdk" not in sys.modules or not hasattr(
                sys.modules["hotaru_sdk"], "_rcub_hotaru_shim"):
            shim = make_hotaru_sdk_shim()
            shim._rcub_hotaru_shim = True
            sys.modules["hotaru_sdk"] = shim
            _prev = sys.modules.get("hotaru")
            if _prev is not None:
                for _k in ("utils", "loader", "inline", "Screen",
                           "InlineCall"):
                    if hasattr(_prev, _k) and not hasattr(shim, _k):
                        setattr(shim, _k, getattr(_prev, _k))
            sys.modules["hotaru"] = shim
            sys.modules["hotaru_sdk.ui"] = shim.ui
        for path in sorted(module_dir.rglob("*.py")):
            if "files" in path.parts or "workspace" in path.parts \
                    or "migrations" in path.parts:
                continue
            source = path.read_text(encoding="utf-8")
            violations = check_imports(source,
                                       manifest["capabilities"])
            if violations:
                raise PermissionError("; ".join(violations))
            exec(compile(source, str(path), "exec"), namespace)

        handlers: dict[str, Any] = {}
        groups: dict[str, Any] = {}
        subcommands: dict[tuple, Any] = {}
        watchers: dict[str, Any] = {}
        tasks: dict[str, tuple[float, Any]] = {}
        callbacks: dict[str, Any] = {}
        inlines: dict[str, Any] = {}
        screens: dict[str, Any] = {}
        services: dict[str, Any] = {}
        subscribes: list[tuple] = []
        hooks: dict[int, dict[str, Any]] = {}
        sdk_module = SdkModule()
        for value in list(namespace.values()):
            if isinstance(value, type) and issubclass(
                    value, SdkModule) and value is not SdkModule:
                try:
                    sdk_module = value()
                except Exception as exc:
                    raise RuntimeError(
                        "Hotaru Module %s init failed: %s"
                        % (value.__name__, exc))
        # package locales for ctx.t()
        locales = {}
        locales_dir = module_dir / "locales"
        if locales_dir.is_dir():
            for path in sorted(locales_dir.glob("*.json")):
                try:
                    locales[path.stem] = json.loads(
                        path.read_text(encoding="utf-8"))
                except Exception:
                    pass
        sdk_module._locales = locales

        lifecycle = []

        def _schedule(coro, label):
            async def _run():
                try:
                    await coro
                except Exception as exc:
                    self.log.warning(
                        "Hotaru %s %s failed: %s",
                        module_id, label, exc)
                    raise
            try:
                task = asyncio.get_running_loop().create_task(_run())
            except RuntimeError:
                asyncio.run(_run())
                return
            lifecycle.append(task)

        def collect(func, owner_obj=None):
            tag = getattr(func, "__hotaru_sdk__", None)
            marker = getattr(func, "__hotaru_command__", None)
            if marker:
                handlers[marker.name.lower()] = func
                for alias in marker.aliases:
                    handlers[str(alias).lower()] = func
            if not tag:
                wname = getattr(func, "__hotaru_watcher__", None)
                if wname:
                    watchers[str(wname).lower()] = (
                        getattr(func, "__hotaru_listener_event__",
                                "message"), func)
                interval = getattr(func, "__hotaru_task__", None)
                if interval:
                    tasks[func.__name__] = (float(interval), func)
                return
            kind, name, args, opts = tag
            key = str(name).lower()
            if kind == "command":
                handlers[key] = func
                for alias in opts.get("aliases") or ():
                    handlers[str(alias).lower()] = func
            elif kind == "group":
                groups[key] = func
                handlers[key] = func
            elif kind == "subcommand":
                parent = str(args[0]).lower() if args else ""
                subcommands[(parent, key)] = func
            elif kind in ("bot_command", "guest_command"):
                handlers[key] = func
            elif kind == "watcher":
                watchers[key] = (args[0] if args else "message",
                                 func)
            elif kind == "task":
                tasks[key] = (float(opts.get("seconds") or 60), func)
            elif kind == "subscribe":
                subscribes.append((
                    str(args[0]) if args else "",
                    str(args[1]) if len(args) > 1 else key,
                    float(opts.get("seconds") or 1), func))
            elif kind == "service":
                services[str(name)] = func
                sdk_module.services[str(name)] = func
            elif kind in ("error", "before_invoke", "after_invoke"):
                hook_kind = {"before_invoke": "before",
                             "after_invoke": "after"}.get(kind, kind)
                hooks.setdefault(id(owner_obj), {})[hook_kind] = func
            elif kind == "callback":
                callbacks[key] = func
            elif kind == "inline":
                inlines[key] = func
            elif kind == "screen":
                screens[key] = func

        cog_instances = []
        for value in list(namespace.values()):
            if isinstance(value, type) and issubclass(value, Cog) \
                    and value is not Cog:
                try:
                    instance = value()
                except Exception as exc:
                    raise RuntimeError(
                        "Hotaru Cog %s init failed: %s"
                        % (value.__name__, exc))
                cog_instances.append(instance)
                sdk_module.cogs[type(instance).__name__] = instance
                instance._module = sdk_module
                instance._app = sdk_module
                _schedule(instance.cog_load(),
                          "cog_load " + type(instance).__name__)
        for obj in [sdk_module, *cog_instances]:
            for attr in dir(obj):
                if attr in ("module", "cogs", "services"):
                    continue
                try:
                    func = getattr(obj, attr)
                except Exception:
                    continue
                if callable(func):
                    collect(func, obj)
        # classic namespace-level handlers + __command_meta__
        for name, func in list(namespace.items()):
            if not callable(func) or isinstance(func, type):
                continue
            collect(func, None)
            meta = getattr(func, "__command_meta__", None) or getattr(
                func, "_command_meta", None)
            if isinstance(meta, dict) and meta.get("name"):
                handlers.setdefault(str(meta["name"]).lower(), func)
        for value in list(namespace.values()):
            if isinstance(value, type) and value is not Cog \
                    and not issubclass(value, (Cog, SdkModule)) \
                    and getattr(value, "__module__", None) in (
                        namespace["__name__"], "__main__", None):
                try:
                    inst = value()
                except Exception:
                    continue
                for attr in dir(inst):
                    if attr == "module":
                        continue
                    try:
                        func = getattr(inst, attr, None)
                    except Exception:
                        continue
                    meta = getattr(func, "__command_meta__", None) \
                        or getattr(func, "_command_meta", None)
                    if isinstance(meta, dict) and meta.get("name"):
                        handlers.setdefault(
                            str(meta["name"]).lower(), func)
        _schedule(sdk_module.setup(), "setup")
        # manifest-declared names resolved from namespace
        if manifest["commands"] == ["__sdk__"]:
            manifest["commands"] = sorted(
                name for name in handlers
                if not name.startswith("__")) or ["__sdk__"]
        for cmd in manifest["commands"]:
            if cmd not in handlers:
                for candidate in (f"command_{cmd}",
                                  f"command_{cmd.replace('-', '_')}",
                                  cmd):
                    if callable(namespace.get(candidate)):
                        handlers[cmd] = namespace[candidate]
                        break
        for _key in ("bot_commands", "guest_commands"):
            for cmd in manifest.get(_key) or []:
                cmd = str(cmd).lower()
                if cmd not in handlers:
                    for candidate in (f"bot_command_{cmd}",
                                      f"guest_command_{cmd}",
                                      f"command_{cmd}", cmd):
                        if callable(namespace.get(candidate)):
                            handlers[cmd] = namespace[candidate]
                            break
        for alias, target in manifest["aliases"].items():
            if target in handlers:
                handlers[alias] = handlers[target]
        for wname in manifest.get("watchers") or []:
            for candidate in (f"watcher_{wname}", wname):
                if callable(namespace.get(candidate)):
                    watchers.setdefault(
                        str(wname).lower(),
                        ("message", namespace[candidate]))
        for tname, interval in (manifest.get("tasks") or {}).items():
            for candidate in (f"task_{tname}", tname):
                if callable(namespace.get(candidate)):
                    try:
                        tasks[str(tname)] = (
                            float(interval), namespace[candidate])
                    except Exception:
                        pass
        subscribers = {}
        for ename in manifest.get("subscribes") or []:
            for candidate in (f"on_{ename}", f"event_{ename}"):
                if callable(namespace.get(candidate)):
                    subscribers[str(ename)] = namespace[candidate]
        for _service, event_name, _secs, func in subscribes:
            subscribers.setdefault(event_name, func)
        for parent, _child in subcommands:
            if parent not in groups and parent not in handlers:
                raise RuntimeError(
                    f"Hotaru subcommand: unknown parent {parent}")
        handlers["__watchers__"] = watchers
        handlers["__tasks__"] = tasks
        handlers["__subscribers__"] = subscribers
        handlers["__subscribes__"] = subscribes
        handlers["__callbacks__"] = callbacks
        handlers["__inlines__"] = inlines
        handlers["__screens__"] = screens
        handlers["__services__"] = services
        handlers["__groups__"] = groups
        handlers["__subcommands__"] = subcommands
        handlers["__hooks__"] = hooks
        handlers["__locales__"] = locales
        handlers["__sdk_module__"] = sdk_module
        handlers["__cogs__"] = cog_instances
        self._lifecycle[module_id] = lifecycle
        _cache[module_id] = (_stamp, handlers)
        return handlers

    async def _await_lifecycle(self, module_id: str) -> None:
        """cog_load/setup are awaited before first dispatch;
        failures surface instead of being swallowed."""
        tasks = self._lifecycle.pop(module_id, [])
        for task in tasks:
            await task

    async def _unload_module_code(self, module_id: str) -> None:
        """Stop tasks, cog_unload (reversed), teardown, drop
        cached code. Errors are logged, unload still proceeds."""
        self._stop_tasks(module_id)
        cache = getattr(self, "_code_cache", None) or {}
        cached = cache.pop(module_id, (None, None))[1]
        self._lifecycle.pop(module_id, None)
        if not cached:
            return
        sdk_module = cached.get("__sdk_module__")
        for cog in reversed(cached.get("__cogs__") or []):
            try:
                result = cog.cog_unload()
                if inspect.isawaitable(result):
                    await result
            except Exception as exc:
                self.log.warning("Hotaru cog_unload %s: %s",
                                 module_id, exc)
        if sdk_module is not None:
            try:
                result = sdk_module.teardown()
                if inspect.isawaitable(result):
                    await result
            except Exception as exc:
                self.log.warning("Hotaru teardown %s: %s",
                                 module_id, exc)

    def _merged_lexicon(self, manifest, handlers):
        lexicon = dict(manifest.get("lexicon") or {})
        for lang, phrases in (handlers.get("__locales__")
                              or {}).items():
            merged = dict(lexicon.get(lang) or {})
            if isinstance(phrases, dict):
                merged.update(phrases)
            lexicon[lang] = merged
        return lexicon

    async def _make_ctx(self, event, module_id, manifest, handlers,
                        args="", command_name=""):
        attachment = reply_att = reply_msg = None
        if event is not None:
            attachment, reply_att, reply_msg = \
                await _resolve_attachments(event)
        cache = getattr(self, "_state_cache", None)
        if cache is None:
            cache = self._state_cache = {}
        if module_id not in cache:
            cache[module_id] = await self._state_all(module_id)
        return ModuleContext(
            self, module_id, event, manifest["capabilities"],
            self._merged_lexicon(manifest, handlers),
            attachment=attachment, args=args,
            config=await self._module_config(module_id),
            reply_attachment=reply_att, reply_message=reply_msg,
            command_name=command_name)

    async def _dispatch_sdk(self, event, module_id, manifest,
                            handlers, handler, ctx, raw_args,
                            invocation):
        """Upstream dispatcher semantics: rules (check/cooldown/
        concurrency incl. owner/private/group), before/after/
        error hooks, typed argument conversion."""
        rules = list(getattr(handler, "__hotaru_rules__", []))
        hooks = (handlers.get("__hooks__") or {}).get(
            id(getattr(handler, "__self__", None))) or {}
        acquired = []
        try:
            for rule, value in rules:
                if rule == "check":
                    outcome = value(ctx)
                    if inspect.isawaitable(outcome):
                        outcome = await outcome
                    if not outcome:
                        raise CheckFailed("check")
                elif rule == "concurrency":
                    if not value.acquire(False):
                        raise CheckFailed("concurrency")
                    acquired.append(value)
                elif rule == "cooldown":
                    count, duration = value
                    bucket = self._cooldowns.setdefault(
                        (module_id, handler.__qualname__,
                         ctx.chat_id, ctx.sender_id),
                        collections.deque())
                    now = time.monotonic()
                    while bucket and bucket[0] <= now - duration:
                        bucket.popleft()
                    if len(bucket) >= count:
                        raise CheckFailed("cooldown")
                    bucket.append(now)
                    if len(self._cooldowns) > 4096:
                        self._cooldowns.pop(
                            next(iter(self._cooldowns)))
            if "before" in hooks:
                result = hooks["before"](ctx)
                if inspect.isawaitable(result):
                    await result
            converted = None
            if getattr(handler, "__hotaru_sdk__", None):
                try:
                    converted = await _typed_args(
                        handler, ctx, raw_args)
                except (SDKError, ValueError, TypeError,
                        OverflowError) as exc:
                    raise ArgumentError(str(exc)) from exc
            if converted is not None:
                pos, named = converted
                result = handler(ctx, *pos, **named)
            else:
                try:
                    params = [
                        q for q in inspect.signature(handler)
                        .parameters.values()
                        if q.kind in (q.POSITIONAL_ONLY,
                                      q.POSITIONAL_OR_KEYWORD)]
                    var = any(
                        q.kind == q.VAR_POSITIONAL
                        for q in inspect.signature(handler)
                        .parameters.values())
                except (TypeError, ValueError):
                    params, var = [1, 2], False
                result = handler(ctx, invocation) \
                    if (var or len(params) >= 2) else handler(ctx)
            if inspect.isawaitable(result):
                result = await result
            if "after" in hooks:
                hook_result = hooks["after"](ctx)
                if inspect.isawaitable(hook_result):
                    await hook_result
            return result
        except Exception as exc:
            if "error" in hooks:
                result = hooks["error"](ctx, exc)
                if inspect.isawaitable(result):
                    result = await result
                return result
            if isinstance(exc, CheckFailed):
                return None
            if isinstance(exc, ArgumentError):
                text = "Проверь аргументы" \
                    if ctx.language == "ru" else "Check arguments"
                if event is not None:
                    await self._deliver(
                        event, f"{text} · {exc}", reply=False,
                        parse_mode=None)
                return None
            raise
        finally:
            for gate in acquired:
                gate.release()

    async def _run_module_command(self, event: Any, module_id: str,
                                  cmd: str, args: list[str]) -> None:
        entry = self._modules[module_id]
        manifest = entry["manifest"]
        handlers = self._load_module_code(module_id)
        await self._await_lifecycle(module_id)
        if module_id not in self._migrated:
            self._migrated.add(module_id)
            try:
                await self._apply_migrations(manifest)
            except Exception as exc:
                self.log.warning("Hotaru migrations %s: %s",
                                 module_id, exc)
        handler = handlers.get(cmd)
        if handler is None:
            await self.edit(event, f"У модуля нет хендлера {cmd}",
                            as_html=True)
            return
        raw_args = getattr(event, "args", None) or " ".join(args)
        raw_args = str(raw_args)
        # group/subcommand hierarchy: first word selects child
        if cmd in (handlers.get("__groups__") or {}):
            try:
                words = shlex.split(raw_args)
            except ValueError:
                words = raw_args.split()
            if words:
                child = (handlers.get("__subcommands__")
                         or {}).get((cmd, words[0].lower()))
                if child is not None:
                    handler = child
                    raw_args = raw_args.split(None, 1)[1] \
                        if len(raw_args.split(None, 1)) > 1 else ""
                    args = args[1:]
        ctx = await self._make_ctx(event, module_id, manifest,
                                   handlers, args=raw_args,
                                   command_name=cmd)
        invocation = types.SimpleNamespace(
            name=cmd, command=cmd, args=tuple(args),
            raw_args=raw_args, chat_id=event.chat_id,
            sender_id=getattr(event, "sender_id", None),
            message_id=getattr(event, "id", None),
            prefix=self._p(), attachment=ctx.attachment,
            reply_attachment=ctx.reply_attachment, ctx=ctx,
            source="command")
        result = await self._dispatch_sdk(
            event, module_id, manifest, handlers, handler, ctx,
            raw_args, invocation)
        if isinstance(result, str) and result:
            await self._deliver(event, result, reply=False)

    async def _route_screen_inline_callback(
            self, event, module_id, kind, name, payload=None):
        """Route collected @screen/@inline/@callback handlers.
        Screen/inline receive (ctx, invocation); callback the
        same with the callback payload. Returns handler result
        or None when the module has no such handler."""
        entry = self._modules.get(module_id)
        if not entry or not entry.get("enabled"):
            return None
        manifest = entry["manifest"]
        handlers = self._load_module_code(module_id)
        await self._await_lifecycle(module_id)
        store = {"screen": "__screens__", "inline": "__inlines__",
                 "callback": "__callbacks__"}[kind]
        handler = (handlers.get(store) or {}).get(str(name).lower())
        if handler is None:
            return None
        ctx = await self._make_ctx(event, module_id, manifest,
                                   handlers, command_name=name)
        invocation = types.SimpleNamespace(
            name=name, command=name, args=(), raw_args="",
            chat_id=getattr(event, "chat_id", None),
            sender_id=getattr(event, "sender_id", None),
            message_id=getattr(event, "id", None),
            prefix=self._p(), ctx=ctx, source=kind,
            payload=payload, arg=payload)
        result = await self._dispatch_sdk(
            event, module_id, manifest, handlers, handler, ctx,
            "", invocation)
        if isinstance(result, str) and result and event is not None:
            await self._deliver(event, result, reply=False)
        return result

    async def _module_config(self, module_id: str) -> dict[str, Any]:
        entry = self._modules.get(module_id) or {}
        schema = (entry.get("manifest") or {}).get("config_schema") or {}
        defaults = {}
        for key, spec in schema.items():
            defaults[key] = spec.get("default") if isinstance(spec, dict) else spec
        raw = await self._db_get_module("cfg_", module_id)
        saved = json.loads(raw) if raw else {}
        merged = {**defaults, **saved}
        for key, spec in schema.items():
            if key in merged:
                try:
                    merged[key] = _validate_config_value(
                        key, spec, merged[key])
                except ValueError:
                    merged[key] = defaults.get(key)
        return merged

    async def _module_config_save(self, module_id: str, config: dict) -> None:
        await self.db.db_set(self.name,
                             self._db_key("cfg_", module_id),
                             json.dumps(config, ensure_ascii=False))

    async def _apply_migrations(self, manifest: dict) -> None:
        """Classic manifest migrations (rename/set_default) plus
        upstream package migrations/*.py upgrade(ctx), tracked
        in state _sdk_migrations like upstream."""
        module_id = manifest["id"]
        state = await self._state_all(module_id)
        migrations = manifest.get("migrations") or {}
        if migrations:
            applied = state.get("__migrations__") or []
            for name, steps in migrations.items():
                if name in applied:
                    continue
                for step in steps if isinstance(steps, list) else []:
                    if isinstance(step, dict) and "rename" in step:
                        old, new_key = step["rename"]
                        if old in state:
                            state[new_key] = state.pop(old)
                    elif isinstance(step, dict) \
                            and "set_default" in step:
                        key, value = step["set_default"]
                        state.setdefault(key, value)
                applied.append(name)
            state["__migrations__"] = applied
            await self._state_save(module_id, state)
        migrations_dir = self._home() / "modules" / module_id \
            / "migrations"
        if not migrations_dir.is_dir():
            return
        done = set(state.get("_sdk_migrations") or [])
        cache = getattr(self, "_state_cache", None)
        if cache is None:
            cache = self._state_cache = {}
        cache[module_id] = state
        for path in sorted(migrations_dir.glob("*.py")):
            if path.name in done:
                continue
            source = path.read_text(encoding="utf-8")
            violations = check_imports(
                source, manifest["capabilities"])
            if violations:
                raise PermissionError("; ".join(violations))
            namespace = {"__name__": f"hotaru_migration_{path.stem}",
                         "__file__": str(path)}
            exec(compile(source, str(path), "exec"), namespace)
            upgrade = namespace.get("upgrade")
            if not callable(upgrade):
                raise RuntimeError(
                    f"миграция {path.name}: нет upgrade(ctx)")
            caps = list(manifest["capabilities"])
            if "state" not in caps:
                caps.append("state")
            ctx = ModuleContext(
                self, module_id, None, caps,
                manifest.get("lexicon") or {},
                config=await self._module_config(module_id))
            result = upgrade(ctx)
            if inspect.isawaitable(result):
                await result
            done.add(path.name)
            state = cache.get(module_id) or state
            state["_sdk_migrations"] = sorted(done)
            await self._state_save(module_id, state)

    async def _publish(self, source_id: str, event_name: str,
                       data: Any) -> int:
        delivered = 0
        for module_id, entry in self._modules.items():
            if module_id == source_id or not entry.get("enabled"):
                continue
            manifest = entry["manifest"]
            if "events" not in manifest["capabilities"]:
                continue
            try:
                handlers = self._load_module_code(module_id)
            except Exception:
                continue
            subscribed = event_name in (
                manifest.get("subscribes") or []) or any(
                ev == event_name for _svc, ev, _s, _f
                in handlers.get("__subscribes__") or [])
            if not subscribed:
                continue
            # peek/ack queue for @subscribe dispatch
            queue = self._ext_queues.setdefault(
                (module_id, event_name), [])
            queue.append({"id": len(queue) + int(time.time() * 1000),
                          "event": event_name, "data": data,
                          "source": source_id})
            try:
                handler = (handlers.get("__subscribers__")
                           or {}).get(event_name)
                # @subscribe handlers are driven by their poll
                # loop (peek/ack), not called directly here.
                direct = handler if event_name in (
                    manifest.get("subscribes") or []) else None
                if direct:
                    ctx = await self._make_ctx(
                        None, module_id, manifest, handlers)
                    result = direct(ctx, data)
                    if inspect.isawaitable(result):
                        await result
                    delivered += 1
            except Exception as exc:
                self.log.warning("Hotaru publish %s -> %s: %s",
                                 event_name, module_id, exc)
        return delivered

    def _start_tasks(self, module_id: str) -> None:
        self._stop_tasks(module_id)
        entry = self._modules.get(module_id) or {}
        manifest = entry.get("manifest") or {}
        if not entry.get("enabled"):
            return
        try:
            handlers = self._load_module_code(module_id)
        except Exception:
            return
        jobs = []
        for _name, (interval, func) in (
                handlers.get("__tasks__") or {}).items():
            # Upstream semantics: declared interval as-is
            # (no 10s clamp); only guard non-positive values.
            interval = float(interval)
            if interval <= 0:
                interval = 60.0
            async def _loop(func=func, interval=interval):
                while True:
                    await asyncio.sleep(interval)
                    try:
                        await self._await_lifecycle(module_id)
                        ctx = await self._make_ctx(
                            None, module_id, manifest, handlers)
                        result = func(ctx)
                        if inspect.isawaitable(result):
                            await result
                    except asyncio.CancelledError:
                        raise
                    except Exception as exc:
                        self.log.warning("Hotaru task %s: %s",
                                         module_id, exc)
            jobs.append(asyncio.create_task(_loop()))
        for service, event_name, seconds, func in (
                handlers.get("__subscribes__") or []):
            async def _sub_loop(service=service,
                                event_name=event_name,
                                seconds=max(float(seconds), 0.05),
                                func=func):
                while True:
                    await asyncio.sleep(seconds)
                    try:
                        await self._await_lifecycle(module_id)
                        ctx = await self._make_ctx(
                            None, module_id, manifest, handlers)
                        event = await ctx.ext.peek(service,
                                                   event_name)
                        if event:
                            result = func(ctx, event)
                            if inspect.isawaitable(result):
                                await result
                            await ctx.ext.ack(service, event_name,
                                              event["id"])
                    except asyncio.CancelledError:
                        raise
                    except Exception as exc:
                        self.log.warning(
                            "Hotaru subscribe %s: %s",
                            module_id, exc)
            jobs.append(asyncio.create_task(_sub_loop()))
        if jobs:
            self._task_jobs[module_id] = jobs

    def _stop_tasks(self, module_id: str) -> None:
        for job in self._task_jobs.pop(module_id, []):
            job.cancel()

    async def _run_watchers(self, event: Any) -> None:
        # Event type as far as RCUB event data allows.
        if getattr(event, "edited", False) or getattr(
                event, "is_edit", False):
            event_type = "edit"
        elif getattr(event, "action", None) is not None:
            event_type = "service"
        else:
            event_type = "message"
        for module_id, entry in self._modules.items():
            if not entry.get("enabled"):
                continue
            manifest = entry["manifest"]
            try:
                handlers = self._load_module_code(module_id)
                watchers = handlers.get("__watchers__") or {}
                if not watchers:
                    continue
                await self._await_lifecycle(module_id)
                for wanted, func in watchers.values():
                    if wanted not in ("message", event_type, "*",
                                      None):
                        continue
                    ctx = await self._make_ctx(
                        event, module_id, manifest, handlers)
                    ctx.invocation_source = event_type
                    result = func(ctx)
                    if inspect.isawaitable(result):
                        await result
            except Exception as exc:
                self.log.warning("Hotaru watcher %s: %s",
                                 module_id, exc)

    async def _dispatch(self, event: Any, module_id: str, cmd: str,
                        args: list[str]) -> None:
        entry = self._modules.get(module_id)
        if not entry or not entry.get("enabled"):
            return
        mode = str(self.config.get("kernel_mode") or "photo")
        if mode == "xray":
            lock = self._chat_locks.setdefault(event.chat_id, asyncio.Lock())
            async with lock:
                await self._run_module_command(event, module_id, cmd, args)
        elif mode == "router":
            self._router_counter += 1
            await self._run_module_command(event, module_id, cmd, args)
        else:  # photo / compat: await, иначе вывод/ошибки теряются
            await self._run_module_command(event, module_id, cmd, args)

    @watcher(no_forwards=True)
    async def _watch_hotaru_commands(self, event: Any) -> None:
        # Commands dispatch through the main registry only; this
        # watcher runs module watchers for non-command messages.
        if not self.config.get("enabled"):
            return
        msg = getattr(event, "message", event)
        if getattr(msg, "via_bot_id", None):
            return
        text = (getattr(msg, "message", None) or getattr(msg, "raw_text", "")
                or "").strip()
        prefix = self._p()
        if text.startswith(prefix) and not text.startswith(prefix * 2):
            body = text[len(prefix):].strip()
            cmd = body.split()[0].lower() if body else ""
            known = cmd in CONTROL_COMMANDS or any(
                e.get("enabled") and (cmd in e["manifest"]["commands"]
                                      or cmd in e["manifest"]["aliases"])
                for e in self._modules.values())
            if known:
                return
        if self._is_owner(event):
            await self._run_watchers(event)

    # ------------------------------------------------------------ commands
    def _dashboard(self) -> str:
        mode = str(self.config.get("kernel_mode") or "photo")
        rows = "".join(
            f"<tr><td valign=\"middle\"><b>{html.escape(e['manifest']['name'])}</b> "
            f"<code>{html.escape(mid)}</code></td>"
            f"<td valign=\"middle\">v{html.escape(e['manifest']['version'])} · "
            f"{'вкл' if e.get('enabled') else 'выкл'}</td></tr>"
            for mid, e in self._modules.items()) or \
            "<tr><td>—</td><td>модулей нет, ответь на .hmod командой im</td></tr>"
        p = self._p()
        return (
            f"<p>🔥 <b>Hotaru в MCUB</b> · ядро <b>{html.escape(mode)}</b></p><hr/>"
            f"<table bordered compact><tr><th>Модуль</th><th>Версия</th></tr>"
            f"{rows}</table>"
            f"<p><code>{p}im</code> ответом на .hmod/.hkernel/.hbk · "
            f"<code>{p}um &lt;имя&gt;</code> выгрузить · "
            f"<code>{p}man</code> список модулей</p>")

    @command("hotaru", alias=["ht"], doc_ru="Панель Hotaru в MCUB")
    async def cmd_hotaru(self, event: Event) -> None:
        await self._show_form(event, self._dashboard())

    @command("ld", doc_ru="Установить .hmod/.hkernel ответом на файл или по URL")
    async def cmd_ld(self, event: Event) -> None:
        args = self.args_raw(event).strip()
        if args.startswith("http"):
            aiohttp = _get_aiohttp()
            if aiohttp is None:
                await self.edit(event, "aiohttp не установлен", as_html=True)
                return
            if not args.startswith("https://"):
                await self.edit(event, "Только https URL", as_html=True)
                return
            try:
                _validate_fetch_url(args)
            except ValueError as exc:
                await self.edit(event, "🚫 %s" % html.escape(str(exc)),
                                as_html=True)
                return
            async with _pinned_session(aiohttp, 60) as session:
                async with session.get(args) as resp:
                    if resp.status != 200:
                        await self.edit(event, "❌ HTTP %s" % resp.status, as_html=True)
                        return
                    data = b""
                    async for chunk in resp.content.iter_chunked(262144):
                        data += chunk
                        if len(data) > MAX_HMOD_BYTES:
                            await self.edit(event, "Файл больше лимита 512 МБ", as_html=True)
                            return
            _name = args.split("?")[0].split("#")[0].rsplit("/", 1)[-1]
            if _name.lower().endswith(".hkernel"):
                await self._stage_kernel(event, data, _name)
            elif _name.lower().endswith(".hbk"):
                await self.edit(event, "❌ .hbk по URL не восстанавливается, ответь на файл: <code>%sim</code>" % self._p(), as_html=True)
            else:
                await self._stage_install(event, data, _name)
            return
        if not event.is_reply:
            await self.edit(
                event, f"Ответь на файл .hmod/.hkernel: <code>{self._p()}im</code>",
                as_html=True)
            return
        reply = await event.get_reply_message()
        if reply is None or not getattr(reply, "document", None):
            await self.edit(event, "Нужен файл в реплае", as_html=True)
            return
        file_name = next((getattr(a, "file_name", None)
                          for a in reply.document.attributes or []
                          if getattr(a, "file_name", None)), None) \
            or getattr(reply.document, "name", None) \
            or getattr(reply.document, "file_name", None) \
            or getattr(getattr(reply, "file", None), "name", None) \
            or "module.hmod"
        size = getattr(reply.document, "size", 0) \
            or getattr(getattr(reply, "file", None), "size", 0) or 0
        if size > MAX_HMOD_BYTES:
            await self.edit(event, "Файл больше лимита 512 МБ", as_html=True)
            return
        try:
            data = await _download_message_bytes(
                reply, file_name, size, strict_size=True)
        except Exception as exc:
            await self.edit(
                event, f"❌ {html.escape(str(exc)[:600])}", as_html=True)
            return
        if file_name.endswith(".hkernel"):
            await self._stage_kernel(event, data, file_name)
        else:
            await self._stage_install(event, data, file_name)

    def _resolve_module_id(self, wanted: str):
        wanted = str(wanted or "").strip()
        for mid, entry in self._modules.items():
            manifest = entry.get("manifest") or {}
            if wanted.lower() in (mid.lower(),
                                  str(manifest.get("name") or "").lower(),
                                  str(manifest.get("id") or "").lower()):
                return mid
        return None

    @command("hmods", doc_ru="Внутренний Hotaru: remove/enable/disable (выгрузка — .um)")
    async def cmd_hmods(self, event: Event) -> None:
        args = self.args_raw(event).strip().split()
        if len(args) >= 2 and args[0] in ("config", "reload", "docs"):
            action = args[0]
            module_id = self._resolve_module_id(args[1])
            if module_id is None:
                await self.edit(event, "Нет такого модуля", as_html=True)
                return
            manifest = self._modules[module_id]["manifest"]
            if action == "reload":
                await self._unload_module_code(module_id)
                self._migrated.discard(module_id)
                self._start_tasks(module_id)
                await self.edit(event, f"♻️ {html.escape(module_id)} перезагружен из файла (hot-reload)", as_html=True)
                return
            if action == "docs":
                await self.edit(event, f"<pre>{html.escape(module_docs(manifest))}</pre>", as_html=True)
                return
            cfg = await self._module_config(module_id)
            schema = manifest.get("config_schema") or {}
            rows = "".join(
                f"<tr><td>{html.escape(str(k))}</td><td>{html.escape(str(cfg.get(k)))}</td>"
                f"<td>{html.escape(str((v or {}).get('description', '') if isinstance(v, dict) else ''))}</td></tr>"
                for k, v in schema.items()) or "<tr><td>—</td><td>config_schema пуста</td><td></td></tr>"
            await self._show_form(event,
                f"<p>⚙️ <b>{html.escape(manifest['name'])}</b> · настройки</p><hr/>"
                f"<table bordered compact><tr><th>Ключ</th><th>Значение</th><th>Описание</th></tr>{rows}</table>"
                f"<p>Менять: <code>{self._p()}cfg {html.escape(str(manifest.get('name') or module_id))}</code></p>")
            return
        if len(args) >= 4 and args[0] == "set":
            module_id, key = self._resolve_module_id(args[1]), args[2]
            value = " ".join(args[3:])
            if module_id is None:
                await self.edit(event, "Нет такого модуля", as_html=True)
                return
            raw = await self._db_get_module("cfg_", module_id)
            saved = json.loads(raw) if raw else {}
            try:
                parsed = json.loads(value)
            except Exception:
                parsed = value
            schema = (self._modules[module_id]["manifest"]
                      .get("config_schema") or {})
            if key in schema:
                try:
                    parsed = _validate_config_value(
                        key, schema[key], parsed)
                except ValueError as exc:
                    await self.edit(
                        event, f"❌ {html.escape(str(exc))}",
                        as_html=True)
                    return
            saved[key] = parsed
            await self.db.db_set(self.name,
                                 self._db_key("cfg_", module_id),
                                 json.dumps(saved, ensure_ascii=False))
            await self.edit(event, f"✅ {html.escape(module_id)}.{html.escape(key)} = {html.escape(value)}", as_html=True)
            return
        if len(args) == 2 and args[0] in ("remove", "enable", "disable"):
            action = args[0]
            module_id = self._resolve_module_id(args[1])
            if module_id is None:
                await self.edit(event, "Нет такого модуля", as_html=True)
                return
            _manifest = self._modules[module_id]["manifest"]
            if action == "remove":
                await self._unload_module_code(module_id)
                del self._modules[module_id]
                import shutil as _shutil
                _shutil.rmtree(self._home() / "modules" / module_id,
                               ignore_errors=True)
            else:
                self._modules[module_id]["enabled"] = action == "enable"
                if action == "enable":
                    self._start_tasks(module_id)
                else:
                    await self._unload_module_code(module_id)
            _sync = getattr(self, "_rcub_sync_hotaru_module", None)
            if _sync:
                _sync(_manifest, action == "enable")
            await self._save_registry()
            await self.edit(event, f"✅ {action} {html.escape(module_id)}",
                            as_html=True)
            return
        await self._show_form(event, self._dashboard())

    # ------------------------------------------------------------ kernels
    async def _stage_kernel(self, event: Any, data: bytes,
                            file_name: str) -> None:
        if not data:
            await self.edit(
                event,
                f"❌ Файл {html.escape(file_name)} пустой (0 байт) — "
                "скачивание не дало данных.",
                as_html=True)
            return
        try:
            # Upstream .hkernel is a JSON document, not Python:
            # {id, version, kernel_api:1, order|children+routes}.
            kernel_doc = None
            try:
                kernel_doc = json.loads(data.decode("utf-8"))
            except Exception:
                kernel_doc = None
            if isinstance(kernel_doc, dict) and kernel_doc.get("id"):
                graph_fields = [f for f in (
                    "children", "routes", "wasm", "decide",
                    "adapters", "formats", "python", "balance",
                    "fallback", "needs", "limits")
                    if kernel_doc.get(f)]
                if graph_fields or kernel_doc.get(
                        "kernel_api") == 1 and kernel_doc.get(
                        "id") not in KERNEL_MODES:
                    raise ValueError(
                        "это .hkernel апстримного Hotaru "
                        "(микроядро-граф: "
                        + ", ".join(graph_fields or ["kernel_api"])
                        + "): RCUB граф ядер не исполняет и молча "
                        "не мапит его в режим; поддерживаются "
                        "только режимы photo/xray/router/compat")
                order = str(kernel_doc.get("order") or "")
                mode = {"parallel": "photo", "per_chat": "xray",
                        "serial": "xray"}.get(order)
                if mode is None:
                    mode = kernel_doc["id"] \
                        if kernel_doc["id"] in KERNEL_MODES else None
                if mode is None:
                    raise ValueError(
                        "неизвестное ядро %s: поддерживаются "
                        "photo/xray/router/compat"
                        % kernel_doc["id"])
                manifest = {"id": str(kernel_doc["id"]),
                            "name": mode, "kernel": kernel_doc}
            else:
                if data[:4] in (b"PK\x03\x04",
                                b"\x28\xb5\x2f\xfd") \
                        or data[:2] == b"\x1f\x8b":
                    manifest, _sources, _files = \
                        self._unpack_bundle(data)
                else:
                    manifest = parse_classic_manifest(
                        data.decode("utf-8"))
            mode = str(manifest.get("name") or "").lower()
            if mode not in KERNEL_MODES:
                mode = next((m for m in KERNEL_MODES
                             if m in manifest["id"].lower()), "photo")
        except Exception as exc:
            await self.edit(event, f"❌ .hkernel: {html.escape(str(exc)[:300])}",
                            as_html=True)
            return
        token = secrets.token_hex(8)
        self._pending[token] = {"kernel_mode": mode, "created": time.time(),
                                "owner": self._me_id}
        confirm = self._rich_button("Подтвердить ядро",
                                    self._cb_kernel_confirm, (token,),
                                    "success")
        cancel = self._rich_button("Отмена", self._cb_install_cancel,
                                   (token,), "danger")
        await self._show_form(
            event,
            f"<p>🛡 <b>Установка ядра {html.escape(mode)}</b></p>"
            f"<p>Подтверди в течение 15 секунд. Текущее ядро сохранится "
            f"для отката в конфиге Hotaru.</p>"
            f"<tg-button-row align=\"left\">{confirm}{cancel}</tg-button-row>")

    async def _cb_kernel_confirm(self, call: Any, token: str) -> None:
        await self._cb_answer(call, "Ядро…")
        pending = self._pending.pop(token, None)
        if not pending or time.time() - pending["created"] > 15:
            await self._refresh(
                call, "<p>❌ 15 секунд истекли, установи ядро заново.</p>")
            return
        if pending.get("owner") != self._me_id:
            await self._refresh(call, "<p>❌ Проверка владельца не пройдена.</p>")
            return
        self._kernel_backup = str(self.config.get("kernel_mode") or "photo")
        self.config["kernel_mode"] = pending["kernel_mode"]
        await self.kernel.save_module_config(
            self.name,
            {k: v for k, v in self.config.to_dict().items() if v is not None})
        await self._refresh(
            call, f"<p>✅ Ядро: <b>{html.escape(pending['kernel_mode'])}</b></p>")

    @command("hkernel", doc_ru="Ядро: photo/xray/router/compat/rollback")
    async def cmd_hkernel(self, event: Event) -> None:
        arg = self.args_raw(event).strip().lower()
        if arg in KERNEL_MODES:
            self._kernel_backup = str(self.config.get("kernel_mode") or "photo")
            self.config["kernel_mode"] = arg
            await self.kernel.save_module_config(
                self.name,
                {k: v for k, v in self.config.to_dict().items()
                 if v is not None})
            await self.edit(event, f"✅ Ядро маршрутизации: <b>{arg}</b>",
                            as_html=True)
            return
        if arg == "rollback" and self._kernel_backup:
            self.config["kernel_mode"] = self._kernel_backup
            await self.edit(
                event, f"↩️ Откат ядра: <b>{self._kernel_backup}</b>",
                as_html=True)
            return
        await self.edit(
            event,
            "Ядра: <b>photo</b> параллельно · <b>xray</b> последовательно "
            "внутри чата · <b>router</b> распределение · <b>compat</b> чужие "
            f"форматы. Сейчас: <b>{self.config.get('kernel_mode')}</b>",
            as_html=True)

    # ------------------------------------------------------------ backup
    @command("hbackup", doc_ru="hbackup now — .hbk; ответом на .hbk — восстановление")
    async def cmd_hbackup(self, event: Event) -> None:
        password = str(self.config.get("backup_password") or "")
        if not password:
            await self.edit(
                event, "Задай пароль бэкапа в конфиге Hotaru (backup_password)",
                as_html=True)
            return
        if event.is_reply:
            reply = await event.get_reply_message()
            if reply is not None and getattr(reply, "document", None):
                try:
                    data = await _download_message_bytes(
                        reply,
                        getattr(reply.document, "name", None)
                        or "backup.hbk",
                        getattr(reply.document, "size", 0) or 0,
                        strict_size=True)
                    plain = hbk_decrypt(data, password)
                    payload = json.loads(plain.decode())
                except Exception as exc:
                    await self.edit(event, f"❌ {html.escape(str(exc))}",
                                    as_html=True)
                    return
                restored = {}
                for module_id, entry in (payload.get("modules") or {}).items():
                    if not isinstance(entry, dict):
                        continue
                    try:
                        manifest = build_manifest(entry.get("manifest") or {})
                    except Exception:
                        continue
                    if manifest["id"] != module_id:
                        continue
                    restored[module_id] = {
                        "manifest": manifest,
                        "enabled": bool(entry.get("enabled", True)),
                        "installed": int(entry.get("installed") or time.time())}
                self._modules = restored
                _sync = getattr(self, "_rcub_sync_hotaru_module", None)
                if _sync:
                    for _e in restored.values():
                        _sync(_e["manifest"], bool(_e.get("enabled")))
                await self._save_registry()
                for module_id, sources in (payload.get("sources") or {}).items():
                    if module_id not in restored:
                        continue
                    module_dir = self._home() / "modules" / module_id
                    module_dir.mkdir(parents=True, exist_ok=True)
                    for name, source in sources.items():
                        try:
                            safe = _safe_package_path(name)
                        except ValueError:
                            continue
                        target = module_dir / safe
                        target.parent.mkdir(parents=True,
                                            exist_ok=True)
                        target.write_text(source, encoding="utf-8")
                for module_id, files in (payload.get("files") or {}).items():
                    if module_id not in restored:
                        continue
                    module_dir = self._home() / "modules" / module_id
                    module_dir.mkdir(parents=True, exist_ok=True)
                    for name, encoded in files.items():
                        try:
                            safe = _safe_package_path(name)
                            blob = base64.b64decode(encoded)
                        except Exception:
                            continue
                        target = module_dir / safe
                        target.parent.mkdir(parents=True,
                                            exist_ok=True)
                        target.write_bytes(blob)
                for module_id in restored:
                    await self._unload_module_code(module_id)
                    if restored[module_id].get("enabled"):
                        self._start_tasks(module_id)
                await self.edit(event, "✅ Бэкап восстановлен", as_html=True)
                return
        sources: dict[str, dict[str, str]] = {}
        files_b64: dict[str, dict[str, str]] = {}
        for module_id in self._modules:
            module_dir = self._home() / "modules" / module_id
            sources[module_id] = {}
            files_b64[module_id] = {}
            if module_dir.is_dir():
                for path in sorted(module_dir.rglob("*")):
                    if not path.is_file() \
                            or "files" in path.parts \
                            or "workspace" in path.parts:
                        continue
                    rel = str(path.relative_to(module_dir))
                    if path.suffix == ".py":
                        sources[module_id][rel] = path.read_text(
                            encoding="utf-8", errors="replace")
                    else:
                        files_b64[module_id][rel] = \
                            base64.b64encode(
                                path.read_bytes()).decode()
        payload = json.dumps(
            {"format": 2, "modules": self._modules,
             "sources": sources, "files": files_b64},
            ensure_ascii=False).encode()
        blob = hbk_encrypt(payload, password)
        path = self._home() / f"hotaru-{int(time.time())}.hbk"
        path.write_bytes(blob)
        await self.client.send_file(
            event.chat_id, str(path), force_document=True,
            caption="🔐 Hotaru backup RCUB (.hbk/HBKM1; с апстримным Hotaru не совместим)")

    # ------------------------------------------------------------ dash/botfather/update
    @command("hdash", doc_ru="Панель Hotaru")
    async def cmd_hdash(self, event: Event) -> None:
        import shutil as _shutil
        tunnel = "cloudflared найден — туннель возможен" \
            if _shutil.which("cloudflared") else \
            "cloudflared нет в Termux (pkg install cloudflared для туннеля)"
        backups = sorted(self._home().glob("hotaru-*.hbk"))
        tasks = sum(len(v) for v in self._task_jobs.values())
        await self._show_form(
            event,
            self._dashboard()
            + f"<p>📊 Модулей: <b>{len(self._modules)}</b> · активных задач: "
              f"<b>{tasks}</b> · бэкапов .hbk: <b>{len(backups)}</b></p>"
            + f"<p>🕸 Singularity/Telegram Serverless из MCUB недоступен: "
              f"это инфраструктура Hotaru+GoyGram. Панель здесь — rich-форма; "
              f"{html.escape(tunnel)}.</p>")

    @command("botfather", doc_ru="Проверка inline-бота и BotFather")
    async def cmd_botfather(self, event: Event) -> None:
        arg = self.args_raw(event).strip().lower()
        if arg == "inline":
            await self.edit(event,
                "В @BotFather: /setinline → выбери бота MCUB → задай placeholder. "
                "Затем перезапусти MCUB, чтобы inline-формы подхватились.", as_html=True)
            return
        if arg == "commands":
            cmds = ["im - Установить модуль (.hmod/.hkernel/.hbk ответом на файл)",
                    "um - Выгрузить модуль по имени",
                    "man - Список модулей"]
            await self.edit(event, "<pre>" + html.escape("\n".join(cmds)) + "</pre>",
                            as_html=True)
            return
        available = False
        username = None
        try:
            info = self.kernel.register.get_use_bot()
            available = bool(info.get("available"))
            username = info.get("username")
        except Exception:
            pass
        await self._show_form(
            event,
            f"<p>🤖 <b>BotFather / inline-бот</b></p><hr/>"
            f"<p>Inline-бот MCUB: <b>{'доступен' if available else 'не настроен'}</b>"
            + (f" @{html.escape(str(username))}" if username else "")
            + "</p><p>Автоматизация через Mini App BotFather и Telegram "
              "Serverless из MCUB недоступна — это возможности Hotaru на "
              "GoyGram. В MCUB бот настраивается его собственным механизмом; "
              "rich-формы Hotaru работают через этого бота.</p>"
              f"<p>Диалог с @BotFather вручную по шагам: "
              f"команды для /setcommands: <code>{self._p()}im</code>, "
              f"<code>{self._p()}um</code>, <code>{self._p()}man</code>. "
              f"Ничего молча не отправляю BotFather без твоего подтверждения.</p>")

    @command("hupdate", doc_ru="Проверка обновлений MCUB-fork")
    async def cmd_hupdate(self, event: Event) -> None:
        aiohttp = _get_aiohttp()
        if aiohttp is None:
            await self.edit(event, "aiohttp не установлен", as_html=True)
            return
        try:
            async with _pinned_session(aiohttp, 30) as session:
                async with session.get(
                        "https://api.github.com/repos/hairpin01/"
                        "MCUB-fork/commits/main") as resp:
                    data = await resp.json()
            sha = str(data.get("sha") or "")[:7]
            message = html.escape(
                str((data.get("commit") or {}).get("message") or "")[:200])
        except Exception as exc:
            await self.edit(event, f"❌ Проверка: {html.escape(str(exc)[:300])}",
                            as_html=True)
            return
        confirm = self._rich_button("Подтвердить", self._cb_update_confirm,
                                    (sha,), "success")
        skip = self._rich_button("Пропустить", self._cb_install_cancel,
                                 ("update",), "danger")
        await self._show_form(
            event,
            f"<p>⬆️ <b>MCUB-fork main</b> <code>{sha}</code></p>"
            f"<blockquote>{message}</blockquote>"
            f"<p>Обновление самого MCUB делается его механизмом в Termux; "
            f"здесь — подтверждение и напоминание сделать бэкап "
            f"(<code>{self._p()}backup</code>).</p>"
            f"<tg-button-row align=\"left\">{confirm}{skip}</tg-button-row>")

    async def _cb_update_confirm(self, call: Any, sha: str) -> None:
        await self._cb_answer(call, "Подтверждено")
        await self._refresh(
            call,
            f"<p>✅ Обновление до <code>{html.escape(sha)}</code> подтверждено. "
            f"Сначала бэкап, потом обновление MCUB в Termux его способом.</p>")


    @command("hcatalog", doc_ru="Каталог Classic-модулей Hotaru (GitHub)")
    async def cmd_hcatalog(self, event: Event) -> None:
        arg = self.args_raw(event).strip()
        if arg.startswith("http"):
            await self.cmd_ld(event)
            return
        aiohttp = _get_aiohttp()
        if aiohttp is None:
            await self.edit(event, "aiohttp не установлен", as_html=True)
            return
        try:
            async with _pinned_session(aiohttp, 30) as session:
                async with session.get(
                        "https://api.github.com/repos/HotaruProject/Hotaru/"
                        "git/trees/main?recursive=1") as resp:
                    data = await resp.json()
            paths = [str(t.get("path")) for t in data.get("tree") or []
                     if str(t.get("path", "")).endswith((".hmod", ".py"))
                     and ("module" in str(t.get("path", "")).lower()
                          or "constellation" in str(t.get("path", "")).lower())][:30]
        except Exception as exc:
            await self.edit(event, f"❌ Каталог: {html.escape(str(exc)[:300])}",
                            as_html=True)
            return
        rows = "".join(f"<tr><td><code>{html.escape(x)}</code></td></tr>"
                       for x in paths) or \
            "<tr><td>В репозитории Hotaru готовых .hmod не нашлось — ставь по URL: " \
            f"<code>{self._p()}im https://…/module.hmod</code></td></tr>"
        await self._show_form(event,
            f"<p>📦 <b>Каталог Hotaru</b></p><hr/>"
            f"<table bordered compact>{rows}</table>"
            f"<p>Установка по прямой ссылке: <code>{self._p()}im https://…</code> "
            f"— дальше Capability Consent, без подтверждения ничего не встанет.</p>")
