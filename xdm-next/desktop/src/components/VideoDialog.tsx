import { useEffect, useRef, useState } from "react";
import { Check, Film, Loader2, Music, TriangleAlert } from "lucide-react";
import { useStore, type VideoRequest } from "../store";
import { api } from "../lib/api";
import type { VideoInfo } from "../types";
import { formatBytes } from "../lib/format";
import { Button, Footer, Header, Shell } from "./Modal";

const AUDIO: [string, string][] = [
  ["mp3", "MP3, plays everywhere"],
  ["m4a", "M4A, usually unconverted"],
  ["opus", "Opus, best quality for its size"],
  ["flac", "FLAC, large, no better than the source"],
];
/** Offered for playlists, whose videos aren't looked up one by one. */
const CAPS = [2160, 1440, 1080, 720, 480];

const name = (h: number) => (h >= 4320 ? `${h}p (8K)` : h >= 2160 ? `${h}p (4K)` : h >= 720 ? `${h}p (HD)` : `${h}p`);

function clock(seconds: number) {
  const s = Math.round(seconds);
  const [h, m] = [Math.floor(s / 3600), Math.floor((s % 3600) / 60)];
  const pad = (n: number) => String(n).padStart(2, "0");
  return h ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
}

/** Look a page up, then choose quality, sound, subtitles or playlist items. */
export function VideoDialog({ request }: { request: VideoRequest }) {
  const { openVideo, settings, notify } = useStore();
  const [url, setUrl] = useState(request.url);
  const [info, setInfo] = useState<VideoInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [audio, setAudio] = useState(false);
  const [quality, setQuality] = useState("best");
  const [container, setContainer] = useState("mp4");
  const [subs, setSubs] = useState<string[]>([]);
  const [cover, setCover] = useState(false);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const turn = useRef(0);
  const close = () => openVideo(null);

  const find = async (address: string) => {
    const mine = ++turn.current;
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      const got = await api.lookupVideo(address.trim());
      if (mine !== turn.current) return;
      setInfo(got);
      setPicked(new Set(got.entries.map((_, i) => i)));
      const usual = settings?.video_quality ?? "best";
      const isAudio = AUDIO.some(([k]) => k === usual);
      const onlyAudio = !got.playlist && !got.qualities.length && got.has_audio;
      setAudio(isAudio || onlyAudio);
      // The usual quality, or the closest one below it that this video has.
      const cap = got.qualities.find((q) => q.height <= Number(usual));
      setQuality(
        isAudio ? usual : onlyAudio ? "mp3" : usual === "best" || got.playlist ? usual : cap ? String(cap.height) : "best"
      );
    } catch (e: any) {
      if (mine === turn.current) setError(String(e?.message || e));
    } finally {
      if (mine === turn.current) setBusy(false);
    }
  };
  useEffect(() => {
    if (request.url) find(request.url);
    return () => void turn.current++;
  }, []);

  const start = async () => {
    const options = { container, subtitles: audio ? [] : subs, embed_thumbnail: cover };
    try {
      if (request.mediaId) await api.grabMedia(request.mediaId, quality, options);
      else if (info!.playlist)
        await api.addVideos(info!.entries.filter((_, i) => picked.has(i)), quality, options, info!.title);
      else await api.addVideos([{ url: info!.url, title: info!.title }], quality, options);
      close();
    } catch (e) {
      notify(e);
    }
  };

  const rows: { key: string; label: string; detail: string }[] = audio
    ? AUDIO.map(([key, text]) => {
        const [label, ...rest] = text.split(", ");
        return { key, label, detail: rest.join(", ") };
      })
    : [
        { key: "best", label: "Best available", detail: info?.qualities[0] ? `${info.qualities[0].height}p` : "" },
        ...(info?.playlist
          ? CAPS.map((h) => ({ key: String(h), label: name(h), detail: "or the closest below" }))
          : (info?.qualities ?? []).map((q) => ({
              key: String(q.height),
              label: name(q.height),
              detail: [q.fps > 30 ? `${q.fps} fps` : "", q.size ? `about ${formatBytes(q.size)}` : ""].filter(Boolean).join(", "),
            }))),
      ];
  const tab = (on: boolean) =>
    `flex flex-1 items-center justify-center gap-1.5 rounded-md py-1.5 text-[13px] disabled:opacity-40 ${
      on ? "bg-ink-900 font-medium text-ink-100 shadow-sm" : "text-ink-400 enabled:hover:text-ink-100"
    }`;

  return (
    <Shell onClose={close} width={info?.playlist ? 660 : 560}>
      <Header title="Download video" icon={<Film size={16} className="text-rose-400" />} onClose={close} />

      {!request.mediaId && (
        <form
          className="flex gap-2 border-b border-ink-700 px-5 py-3"
          onSubmit={(e) => {
            e.preventDefault();
            find(url);
          }}
        >
          <input
            autoFocus={!request.url}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            aria-label="Page address"
            placeholder="Paste the address of a video or playlist page"
            spellCheck={false}
            className="min-w-0 flex-1 rounded-md border border-ink-700 bg-ink-900 px-3 py-1.5 text-[13px] text-ink-100 outline-none placeholder:text-ink-500 focus:border-brand-500"
          />
          <Button disabled={busy || !/^https?:\/\/\S+$/i.test(url.trim())}>Look up</Button>
        </form>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {busy && (
          <div role="status" className="flex flex-col items-center gap-3 py-12 text-[13px] text-ink-300">
            <Loader2 size={26} className="animate-spin text-brand-400" />
            Reading the page…
          </div>
        )}
        {error && (
          <div role="alert" className="flex gap-2.5 py-4 text-[13px] text-ink-100">
            <TriangleAlert size={17} className="mt-px shrink-0 text-rose-400" />
            <p className="select-text">{error}</p>
          </div>
        )}
        {!busy && !error && !info && (
          <p className="py-8 text-center text-[13px] text-ink-400">
            Works with YouTube, Vimeo, TikTok, SoundCloud and over a thousand other sites.
          </p>
        )}
        {info && (
          <div className="space-y-4">
            <div className="flex gap-3">
              {info.thumbnail && (
                <img src={info.thumbnail} alt="" className="h-[72px] w-32 shrink-0 rounded-md bg-ink-750 object-cover" />
              )}
              <div className="min-w-0">
                <p className="line-clamp-2 text-sm font-medium text-ink-100">{info.title}</p>
                <p className="mt-1 text-xs text-ink-400">
                  {[
                    info.uploader,
                    info.playlist ? `${info.entries.length} videos` : info.live ? "Live now" : info.duration ? clock(info.duration) : "",
                  ]
                    .filter(Boolean)
                    .join(", ")}
                </p>
              </div>
            </div>

            {info.playlist && (
              <div className="overflow-hidden rounded-lg border border-ink-700">
                <label className="flex items-center gap-2.5 border-b border-ink-700 bg-ink-800 px-3 py-1.5 text-xs text-ink-300">
                  <input
                    type="checkbox"
                    checked={picked.size === info.entries.length}
                    onChange={(e) => setPicked(new Set(e.target.checked ? info.entries.keys() : []))}
                    className="accent-[rgb(var(--brand-500))]"
                  />
                  {picked.size} of {info.entries.length} chosen
                </label>
                <div className="max-h-44 overflow-y-auto bg-ink-900">
                  {info.entries.map((e, i) => (
                    <label key={i} className="flex cursor-pointer items-center gap-2.5 px-3 py-1.5 text-[13px] hover:bg-ink-850">
                      <input
                        type="checkbox"
                        checked={picked.has(i)}
                        onChange={() => {
                          const next = new Set(picked);
                          if (!next.delete(i)) next.add(i);
                          setPicked(next);
                        }}
                        className="accent-[rgb(var(--brand-500))]"
                      />
                      <span className="min-w-0 flex-1 truncate text-ink-100">{e.title}</span>
                      <span className="tabular-nums text-ink-400">{e.duration ? clock(e.duration) : ""}</span>
                    </label>
                  ))}
                </div>
              </div>
            )}

            <div className="flex gap-1 rounded-lg bg-ink-750 p-1">
              <button
                disabled={!info.playlist && !info.qualities.length && info.has_audio}
                onClick={() => (setAudio(false), audio && setQuality("best"))}
                aria-pressed={!audio}
                className={tab(!audio)}
              >
                <Film size={14} /> Video
              </button>
              <button
                disabled={!info.playlist && !info.has_audio}
                onClick={() => (setAudio(true), !audio && setQuality("mp3"))}
                aria-pressed={audio}
                className={tab(audio)}
              >
                <Music size={14} /> Sound only
              </button>
            </div>

            <div role="radiogroup" aria-label="Quality" className="overflow-hidden rounded-lg border border-ink-700 bg-ink-900">
              {rows.map((r) => (
                <button
                  key={r.key}
                  role="radio"
                  aria-checked={quality === r.key}
                  onClick={() => setQuality(r.key)}
                  className={`flex h-8 w-full items-center gap-3 px-3 text-left text-[13px] ${
                    quality === r.key ? "bg-brand-500/15" : "hover:bg-ink-850"
                  }`}
                >
                  <span className="flex-1 text-ink-100">{r.label}</span>
                  <span className="tabular-nums text-ink-400">{r.detail}</span>
                  <Check size={15} className={quality === r.key ? "text-brand-400" : "invisible"} />
                </button>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-x-6 gap-y-2 text-[13px] text-ink-200">
              {!audio && (
                <label className="flex items-center gap-2">
                  Save as
                  <select
                    value={container}
                    onChange={(e) => setContainer(e.target.value)}
                    className="rounded-md border border-ink-700 bg-ink-900 px-2 py-1 text-[13px] text-ink-100"
                  >
                    <option value="mp4">MP4</option>
                    <option value="mkv">MKV</option>
                  </select>
                </label>
              )}
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={cover}
                  onChange={(e) => setCover(e.target.checked)}
                  className="accent-[rgb(var(--brand-500))]"
                />
                Use the thumbnail as cover
              </label>
            </div>

            {!audio && info.subtitles.length > 0 && (
              <fieldset>
                <legend className="mb-1.5 text-xs text-ink-400">Subtitles to include</legend>
                <div className="flex max-h-24 flex-wrap gap-1.5 overflow-y-auto">
                  {info.subtitles.map((s) => {
                    const on = subs.includes(s.code);
                    return (
                      <button
                        key={s.code}
                        aria-pressed={on}
                        onClick={() => setSubs(on ? subs.filter((c) => c !== s.code) : [...subs, s.code])}
                        className={`rounded-md px-2 py-1 text-xs ${
                          on ? "bg-brand-500 text-white" : "bg-ink-800 text-ink-200 hover:bg-ink-750"
                        }`}
                      >
                        {s.name}
                        {s.auto && " (automatic)"}
                      </button>
                    );
                  })}
                </div>
              </fieldset>
            )}
          </div>
        )}
      </div>

      <Footer>
        <Button onClick={close}>Cancel</Button>
        <Button kind="main" disabled={!info || (info.playlist && !picked.size)} onClick={start}>
          {info?.playlist ? `Download ${picked.size} video${picked.size === 1 ? "" : "s"}` : "Download"}
        </Button>
      </Footer>
    </Shell>
  );
}
