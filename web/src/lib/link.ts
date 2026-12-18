import type { DownloadLink } from './api/types';

/** The link for a browser or a tool. Null if the server sent a path that is not a download of this server. */
export function fullLink(path: string, origin: string): string | null {
  if (!path.startsWith('/api/download/')) return null;
  const url = new URL(path, origin);
  return url.origin === origin && url.pathname.startsWith('/api/download/') ? url.href : null;
}

/**
 * Commands for a terminal. The name comes from the server and stands between quotes in a shell,
 * so a name or a link with any other character gives no command.
 */
export function commands(link: Pick<DownloadLink, 'path' | 'name' | 'archive'>, origin: string): { fastest: string; unpack: string | null } | null {
  const url = fullLink(link.path, origin);
  if (!url || !/^(?!\.{1,2}$)[A-Za-z0-9._-]+$/.test(link.name) || !/^[A-Za-z0-9._\-/:[\]]+$/.test(url)) return null;
  return {
    fastest: `aria2c -x 16 -s 16 -k 16M --file-allocation=none -o '${link.name}' '${url}'`,
    unpack: link.archive ? `tar -xf '${link.name}'` : null,
  };
}
