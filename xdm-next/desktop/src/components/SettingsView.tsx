import { useEffect, useState } from "react";
import {
  FolderOpen,
  Minus,
  Plus,
  Gauge,
  Puzzle,
  Info,
  Magnet,
  ArrowUp,
  HardDrive,
  MonitorDown,
  Bell,
} from "lucide-react";
import { useStore } from "../store";
import { api } from "../lib/api";
import type { Settings } from "../types";
import { FolderRules, ScheduleEditor } from "./SettingsEditors";
import { Choice, TextField } from "./fields";
import { formatBytes } from "../lib/format";
import { BrandMark } from "./TitleBar";

function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="rounded-xl border border-ink-800 bg-ink-850">
      <h3 className="border-b border-ink-800 px-4 py-2.5 text-[11px] font-semibold uppercase tracking-wide text-ink-400">
        {title}
      </h3>
      <div className="divide-y divide-ink-800">{children}</div>
    </section>
  );
}

function Row({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-center gap-4 px-4 py-3">
      <div className="min-w-0 flex-1">
        <div className="text-sm text-ink-100">{label}</div>
        {hint && <div className="mt-0.5 text-xs text-ink-500">{hint}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

function Toggle({
  on,
  onChange,
}: {
  on: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <button
      onClick={() => onChange(!on)}
      className={`relative h-6 w-11 rounded-full transition ${
        on ? "bg-brand-500" : "bg-ink-700"
      }`}
    >
      <span
        className={`absolute top-0.5 h-5 w-5 rounded-full bg-white shadow transition-all ${
          on ? "left-[22px]" : "left-0.5"
        }`}
      />
    </button>
  );
}

function Stepper({
  value,
  min,
  max,
  step = 1,
  onChange,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (v: number) => void;
}) {
  const set = (v: number) => onChange(Math.min(max, Math.max(min, v)));
  return (
    <div className="flex items-center gap-1 rounded-lg border border-ink-700 bg-ink-900 p-0.5">
      <button
        onClick={() => set(value - step)}
        className="grid h-7 w-7 place-items-center rounded-md text-ink-300 hover:bg-ink-750 hover:text-ink-100"
      >
        <Minus size={14} />
      </button>
      <span className="w-8 text-center font-mono text-sm tabular-nums text-ink-100">
        {value}
      </span>
      <button
        onClick={() => set(value + step)}
        className="grid h-7 w-7 place-items-center rounded-md text-ink-300 hover:bg-ink-750 hover:text-ink-100"
      >
        <Plus size={14} />
      </button>
    </div>
  );
}

const SPEED_PRESETS = [0, 1_000_000, 5_000_000, 20_000_000];
const CACHE_PRESETS = [0, 32, 64, 128, 256];

export function SettingsView() {
  const settings = useStore((s) => s.settings);
  const save = useStore((s) => s.saveSettings);
  const [local, setLocal] = useState<Settings | null>(settings);
  const [port, setPort] = useState<number | null>(null);

  useEffect(() => setLocal(settings), [settings]);
  useEffect(() => {
    api.bridgePort().then(setPort).catch(() => {});
  }, []);

  if (!local) return null;

  const update = (patch: Partial<Settings>) => {
    const next = { ...local, ...patch };
    setLocal(next);
    save(next).catch((e) => {
      setLocal(local);
      alert(String(e));
    });
  };

  const changeFolder = async () => {
    const dir = await api.pickFolder(local.download_dir);
    if (dir) update({ download_dir: dir });
  };

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto max-w-2xl space-y-5 p-6">
        <Section title="General">
          <Row label="Download folder" hint={local.download_dir}>
            <button
              onClick={changeFolder}
              className="flex items-center gap-1.5 rounded-lg border border-ink-700 bg-ink-800 px-3 py-1.5 text-sm text-ink-100 hover:border-ink-600"
            >
              <FolderOpen size={15} className="text-ink-400" />
              Change
            </button>
          </Row>
          <Row label="If the file already exists">
            <Choice
              value={local.if_exists}
              options={[["rename", "Keep both"], ["overwrite", "Replace"], ["skip", "Skip"]]}
              onChange={(v) => update({ if_exists: v })}
            />
          </Row>
          <Row
            label="Sort into category folders"
            hint="Video, Audio, Documents, Archives, Images, Programs, Other."
          >
            <Toggle on={local.category_folders} onChange={(v) => update({ category_folders: v })} />
          </Row>
          <FolderRules rules={local.folder_rules} onChange={(v) => update({ folder_rules: v })} />
          <Row label="Keep the server's file date">
            <Toggle on={local.keep_server_date} onChange={(v) => update({ keep_server_date: v })} />
          </Row>
          <Row
            label="Clear finished downloads from the list"
            hint="The files stay on disk."
          >
            <Toggle on={local.remove_completed} onChange={(v) => update({ remove_completed: v })} />
          </Row>
        </Section>

        <Section title="Connections">
          <Row
            label="Connections per download"
            hint="More segments can mean faster downloads on capable servers."
          >
            <Stepper
              value={local.max_connections}
              min={1}
              max={32}
              onChange={(v) => update({ max_connections: v })}
            />
          </Row>
          <Row
            label="Max concurrent downloads"
            hint="How many downloads run at the same time."
          >
            <Stepper
              value={local.max_concurrent}
              min={1}
              max={16}
              onChange={(v) => update({ max_concurrent: v })}
            />
          </Row>
          <Row
            label="Max downloads per site"
            hint="0 = no separate limit. Some sites block several at once."
          >
            <Stepper
              value={local.max_per_host}
              min={0}
              max={16}
              onChange={(v) => update({ max_per_host: v })}
            />
          </Row>
          <Row
            label="Speed limit"
            hint="Cap total download bandwidth. Torrents have their own limit; videos pick up changes when they next start."
          >
            <div className="flex items-center gap-1 rounded-lg border border-ink-700 bg-ink-900 p-0.5">
              <Gauge size={14} className="ml-1.5 text-ink-500" />
              {SPEED_PRESETS.map((s) => (
                <button
                  key={s}
                  onClick={() => update({ speed_limit: s })}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium transition ${
                    local.speed_limit === s
                      ? "bg-brand-500 text-white"
                      : "text-ink-300 hover:bg-ink-750"
                  }`}
                >
                  {s === 0 ? "Off" : `${formatBytes(s)}/s`}
                </button>
              ))}
            </div>
          </Row>
        </Section>

        <Section title="Reliability">
          <Row label="Retries" hint="Failed attempts in a row before giving up.">
            <Stepper
              value={local.max_retries}
              min={0}
              max={50}
              onChange={(v) => update({ max_retries: v })}
            />
          </Row>
          <Row label="Replace stalled connections after" hint="Seconds without any data.">
            <Stepper
              value={local.stall_timeout_secs}
              min={5}
              max={300}
              step={5}
              onChange={(v) => update({ stall_timeout_secs: v })}
            />
          </Row>
          <Row
            label="Verify checksums"
            hint="When you enter one, or the server or metalink provides it."
          >
            <Toggle on={local.verify_hash} onChange={(v) => update({ verify_hash: v })} />
          </Row>
          <Row label="Keep free on disk" hint="Downloads that wouldn't leave this much don't start.">
            <Choice
              value={local.min_free_space_mb}
              options={[[0, "0"], [256, "256 MB"], [1024, "1 GB"], [5120, "5 GB"]]}
              onChange={(v) => update({ min_free_space_mb: v })}
            />
          </Row>
          <Row label="Proxy" hint="Leave empty to use the system proxy. Not used for torrents or FTP.">
            <TextField
              value={local.proxy}
              placeholder="socks5://127.0.0.1:1080"
              onCommit={(v) => update({ proxy: v.trim() })}
            />
          </Row>
        </Section>

        <Section title="Archives">
          <Row
            label="Extract automatically"
            hint="Multi-part archives and encrypted RAR/7z need 7-Zip installed."
          >
            <Toggle on={local.auto_extract} onChange={(v) => update({ auto_extract: v })} />
          </Row>
          {local.auto_extract && (
            <>
              <Row label="Delete archives after extracting">
                <Toggle
                  on={local.delete_archive_after_extract}
                  onChange={(v) => update({ delete_archive_after_extract: v })}
                />
              </Row>
              <Row label="Passwords to try" hint="One per line.">
                <TextField
                  multiline
                  value={local.archive_passwords.join("\n")}
                  onCommit={(v) =>
                    update({ archive_passwords: v.split("\n").filter((p) => p !== "") })
                  }
                />
              </Row>
            </>
          )}
        </Section>

        <Section title="Automation">
          <Row
            label="Schedule"
            hint="Download only at certain times, or limit the speed during the day."
          >
            <Toggle on={local.schedule_enabled} onChange={(v) => update({ schedule_enabled: v })} />
          </Row>
          {local.schedule_enabled && (
            <ScheduleEditor entries={local.schedule} onChange={(v) => update({ schedule: v })} />
          )}
          <Row label="When all downloads finish" hint="Applies once, then turns itself off.">
            <Choice
              value={local.on_finish}
              options={[["nothing", "Do nothing"], ["sleep", "Sleep"], ["quit", "Quit app"]]}
              onChange={(v) => update({ on_finish: v })}
            />
          </Row>
          <Row label="Keep the computer awake while downloading">
            <Toggle on={local.prevent_sleep} onChange={(v) => update({ prevent_sleep: v })} />
          </Row>
          <Row
            label="Resume on launch"
            hint="Continue downloads that were running when the app quit."
          >
            <Toggle on={local.resume_on_startup} onChange={(v) => update({ resume_on_startup: v })} />
          </Row>
          {/Mac/i.test(navigator.userAgent) && (
            <Row label="Watch the clipboard" hint="Offer file, video and torrent links you copy.">
              <Toggle
                on={local.clipboard_monitor}
                onChange={(v) => update({ clipboard_monitor: v })}
              />
            </Row>
          )}
          <Row
            label="Watch a folder"
            hint={
              local.watch_folder ||
              "Add .torrent, metalink and .txt link lists dropped there. Added files are renamed to .added."
            }
          >
            <div className="flex gap-2">
              {local.watch_folder && (
                <button
                  onClick={() => update({ watch_folder: "" })}
                  className="rounded-lg px-3 py-1.5 text-sm text-ink-300 hover:bg-ink-750"
                >
                  Off
                </button>
              )}
              <button
                onClick={async () => {
                  const dir = await api.pickFolder(local.watch_folder || undefined);
                  if (dir) update({ watch_folder: dir });
                }}
                className="rounded-lg border border-ink-700 bg-ink-800 px-3 py-1.5 text-sm text-ink-100 hover:border-ink-600"
              >
                Choose…
              </button>
            </div>
          </Row>
        </Section>

        <Section title="Browser Integration">
          <Row
            label="Browser bridge"
            hint={
              port
                ? `Listening on 127.0.0.1:${port} for the extension.`
                : "Local server the browser extension connects to."
            }
          >
            <Toggle
              on={local.bridge_enabled}
              onChange={(v) => update({ bridge_enabled: v })}
            />
          </Row>
          <Row
            label="Capture downloads & media"
            hint="Let the extension hand off downloads and detected videos."
          >
            <Toggle
              on={local.monitoring_enabled}
              onChange={(v) => update({ monitoring_enabled: v })}
            />
          </Row>
          <div className="flex items-start gap-2.5 px-4 py-3 text-xs text-ink-400">
            <Puzzle size={15} className="mt-0.5 shrink-0 text-brand-400" />
            <span>
              Load the extension from the <code className="text-ink-200">extension/</code>{" "}
              folder via <code className="text-ink-200">chrome://extensions</code>{" "}
              → Developer mode → Load unpacked.
            </span>
          </div>
        </Section>

        <Section title="BitTorrent">
          <Row
            label="Listening port"
            hint="Port for incoming peer connections (0 = random)."
          >
            <input
              type="number"
              min={0}
              max={65535}
              value={local.torrent_port}
              onChange={(e) =>
                update({ torrent_port: Math.min(65535, Math.max(0, +e.target.value || 0)) })
              }
              className="w-24 rounded-lg border border-ink-700 bg-ink-900 px-3 py-1.5 text-right font-mono text-sm text-ink-100 outline-none focus:border-brand-500/60"
            />
          </Row>
          <Row label="DHT" hint="Find peers without a tracker (recommended).">
            <Toggle
              on={local.torrent_enable_dht}
              onChange={(v) => update({ torrent_enable_dht: v })}
            />
          </Row>
          <Row label="UPnP port forwarding" hint="Improves connectivity behind a router.">
            <Toggle
              on={local.torrent_enable_upnp}
              onChange={(v) => update({ torrent_enable_upnp: v })}
            />
          </Row>
          <Row
            label="Add default trackers"
            hint="Announce to well-known public trackers — finds peers faster and speeds up magnet links."
          >
            <Toggle
              on={local.torrent_add_default_trackers}
              onChange={(v) => update({ torrent_add_default_trackers: v })}
            />
          </Row>
          <Row label="Download limit" hint="Cap total torrent download speed.">
            <div className="flex items-center gap-1 rounded-lg border border-ink-700 bg-ink-900 p-0.5">
              <Gauge size={14} className="ml-1.5 text-ink-500" />
              {SPEED_PRESETS.map((s) => (
                <button
                  key={s}
                  onClick={() => update({ torrent_download_limit: s })}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium transition ${
                    local.torrent_download_limit === s
                      ? "bg-brand-500 text-white"
                      : "text-ink-300 hover:bg-ink-750"
                  }`}
                >
                  {s === 0 ? "Off" : `${formatBytes(s)}/s`}
                </button>
              ))}
            </div>
          </Row>
          <Row label="Upload limit" hint="Cap total torrent upload (seeding) speed.">
            <div className="flex items-center gap-1 rounded-lg border border-ink-700 bg-ink-900 p-0.5">
              <ArrowUp size={14} className="ml-1.5 text-ink-500" />
              {SPEED_PRESETS.map((s) => (
                <button
                  key={s}
                  onClick={() => update({ torrent_upload_limit: s })}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium transition ${
                    local.torrent_upload_limit === s
                      ? "bg-brand-500 text-white"
                      : "text-ink-300 hover:bg-ink-750"
                  }`}
                >
                  {s === 0 ? "Off" : `${formatBytes(s)}/s`}
                </button>
              ))}
            </div>
          </Row>
          <Row
            label="Keep seeding after download"
            hint="Continue uploading to peers once the download completes."
          >
            <Toggle
              on={local.torrent_seeding}
              onChange={(v) => update({ torrent_seeding: v })}
            />
          </Row>
          <Row
            label="Disk cache"
            hint="In-memory write buffer so a slow disk doesn't cap peer throughput."
          >
            <div className="flex items-center gap-1 rounded-lg border border-ink-700 bg-ink-900 p-0.5">
              <HardDrive size={14} className="ml-1.5 text-ink-500" />
              {CACHE_PRESETS.map((mb) => (
                <button
                  key={mb}
                  onClick={() => update({ torrent_cache_mb: mb })}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium transition ${
                    local.torrent_cache_mb === mb
                      ? "bg-brand-500 text-white"
                      : "text-ink-300 hover:bg-ink-750"
                  }`}
                >
                  {mb === 0 ? "Off" : `${mb} MB`}
                </button>
              ))}
            </div>
          </Row>
          <div className="flex items-start gap-2.5 px-4 py-3 text-xs text-ink-400">
            <Magnet size={15} className="mt-0.5 shrink-0 text-brand-400" />
            <span>
              Paste a <code className="text-ink-200">magnet:</code> link or a{" "}
              <code className="text-ink-200">.torrent</code> file into “New Download”.
              Port &amp; DHT changes take effect on next launch.
            </span>
          </div>
        </Section>

        <Section title="Application">
          <Row
            label="Run in background"
            hint="Keep downloading from the menu bar / tray when the window is closed — no dock or taskbar icon."
          >
            <Toggle
              on={local.run_in_background}
              onChange={(v) => update({ run_in_background: v })}
            />
          </Row>
          <Row
            label="Notify when downloads start"
            hint="Show a system notification each time a download begins."
          >
            <Toggle
              on={local.notify_on_download_start}
              onChange={(v) => update({ notify_on_download_start: v })}
            />
          </Row>
          <Row label="Notify when downloads finish or fail">
            <Toggle
              on={local.notify_on_download_finish}
              onChange={(v) => update({ notify_on_download_finish: v })}
            />
          </Row>
          <div className="flex items-start gap-2.5 px-4 py-3 text-xs text-ink-400">
            <MonitorDown size={15} className="mt-0.5 shrink-0 text-brand-400" />
            <span className="inline-flex flex-wrap items-center gap-1">
              With background mode on, closing the window keeps XDM Next running.
              Reopen it from the tray icon, and quit from its menu.
              <Bell size={12} className="text-ink-500" />
            </span>
          </div>
        </Section>

        <Section title="About">
          <div className="flex items-center gap-3 px-4 py-4">
            <BrandMark size={40} />
            <div className="flex-1">
              <div className="text-sm font-semibold text-ink-100">
                XDM Next <span className="text-ink-500">v0.1.0</span>
              </div>
              <div className="mt-0.5 flex items-center gap-1.5 text-xs text-ink-500">
                <Info size={12} />
                A modern, fast download manager for macOS & Windows.
              </div>
            </div>
          </div>
        </Section>
      </div>
    </div>
  );
}
