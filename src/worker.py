# Keeps yt-dlp loaded so requests skip its start-up. One JSON request per line in, one answer per line out.
import sys, os, json, threading
from concurrent.futures import ThreadPoolExecutor
out = os.fdopen(os.dup(1), 'w')
sys.stdout = sys.stderr
import yt_dlp
import yt_dlp.extractor.soundcloud as sc

# Search results already say whether a song's audio is only offered encrypted (DRM).
_info = sc.SoundcloudBaseIE._extract_info_dict
def _marked(self, info, *a, **k):
    d = _info(self, info, *a, **k)
    try:
        p = [((t.get('format') or {}).get('protocol') or '') for t in ((info.get('media') or {}).get('transcodings') or [])]
        if isinstance(d, dict) and p and all(x.startswith(('ctr-', 'cbc-')) for x in p): d['nimbus_drm'] = True
    except Exception: pass
    return d
sc.SoundcloudBaseIE._extract_info_dict = _marked
from yt_dlp.networking.exceptions import TransportError

class Quiet:
    def debug(self, m): pass
    info = warning = error = debug

class Y(yt_dlp.YoutubeDL):
    def urlopen(self, req):
        u = req if isinstance(req, str) else req.url
        # yt-dlp checks each song's full-size cover one by one; that is most of a search's wait and is not used here.
        if 'sndcdn.com/' in u and '-original.' in u:
            raise TransportError('skipped')
        return super().urlopen(req)

BASE = {'quiet': True, 'no_warnings': True, 'noprogress': True, 'socket_timeout': 12, 'retries': 2, 'extractor_retries': 1, 'skip_download': True, 'logger': Quiet()}
local, lock = threading.local(), threading.Lock()

def get(kind):
    y = getattr(local, kind, None)
    if y is None:
        o = dict(BASE)
        if kind == 'list': o['extract_flat'] = 'in_playlist'
        else: o.update(format='ba/b', noplaylist=True)
        if kind == 'fast': o['extractor_args'] = {'soundcloud': {'formats': ['hls_aac', 'http_mp3', 'hls_mp3']}}
        y = Y(o)
        setattr(local, kind, y)
    return y

def slim(d):
    return {k: d.get(k) for k in ('id', 'title', 'uploader', 'uploader_id', 'uploader_url', 'webpage_url', 'url', 'duration', 'view_count', 'thumbnails', 'format_id', 'format_note', 'nimbus_drm')}

def work(r):
    try:
        if r['op'] == 'list':
            y = get('list')
            y.params['playlist_items'] = r['items']
            d = y.sanitize_info(y.extract_info(r['url'], download=False))
        else:
            try: y = get('fast'); d = y.extract_info(r['url'], download=False)
            except yt_dlp.utils.DownloadError: y = get('full'); d = y.extract_info(r['url'], download=False)
            d = y.sanitize_info(d)
        v = slim(d)
        if r['op'] == 'track': v['description'] = d.get('description')
        if d.get('entries') is not None: v['entries'] = [slim(e) for e in d['entries'] if e]
        a = {'id': r['id'], 'ok': v}
    except BaseException as e:
        a = {'id': r['id'], 'err': str(e)}
    with lock:
        out.write(json.dumps(a) + '\n')
        out.flush()

pool = ThreadPoolExecutor(5)
for k in range(2): pool.submit(lambda: (get('list'), get('fast')))
for line in sys.stdin: pool.submit(work, json.loads(line))
os._exit(0)
