# Elys local/remote storage and tl_cache facades.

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
