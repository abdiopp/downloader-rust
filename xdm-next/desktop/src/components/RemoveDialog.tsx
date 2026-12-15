import { useState } from "react";
import { useStore } from "../store";
import { api } from "../lib/api";
import { isDone, TRASH } from "../lib/downloads";
import { Button, Footer, Header, Shell } from "./Modal";

export function RemoveDialog({ ids }: { ids: string[] }) {
  const { downloads, settings, askRemove, notify } = useStore();
  const [files, setFiles] = useState(false);
  const items = downloads.filter((d) => ids.includes(d.id));
  const close = () => askRemove(null);
  if (!items.length) return null;

  const done = items.filter(isDone);
  // The torrent engine deletes its files itself, for good.
  const forGood = !settings?.use_trash || done.some((d) => d.source === "torrent");
  const many = done.length > 1;
  const remove = () => {
    close();
    // What an unfinished download left behind is useless without its entry.
    for (const d of items) api.remove(d.id, !isDone(d) || files).catch(notify);
  };

  return (
    <Shell onClose={close} width={440}>
      <Header title={items.length > 1 ? `Delete ${items.length} downloads?` : "Delete this download?"} onClose={close} />
      <div className="space-y-3 px-5 py-4 text-[13px] text-ink-300">
        {items.length === 1 && <p className="break-words font-medium text-ink-100">{items[0].filename}</p>}
        {items.length > done.length && <p>What has been downloaded so far will be deleted.</p>}
        {done.length > 0 && (
          <label className="flex cursor-pointer items-start gap-2.5 text-ink-100">
            <input
              type="checkbox"
              checked={files}
              onChange={(e) => setFiles(e.target.checked)}
              className="mt-0.5 accent-[rgb(var(--brand-500))]"
            />
            {forGood
              ? `Also delete the finished file${many ? "s" : ""} for good`
              : `Also move the finished file${many ? "s" : ""} to the ${TRASH}`}
          </label>
        )}
      </div>
      <Footer>
        <Button onClick={close}>Cancel</Button>
        <Button kind="danger" autoFocus onClick={remove}>
          Delete
        </Button>
      </Footer>
    </Shell>
  );
}
