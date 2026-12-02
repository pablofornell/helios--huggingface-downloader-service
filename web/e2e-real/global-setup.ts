import { checkInterface, makeServer } from './server.mjs';
import { PORTS } from './fixtures';

/** Fails early with a clear text when the binary is missing or older than web/dist. */
export default async function setup(): Promise<void> {
  const server = await makeServer({ port: PORTS + 15 });
  try {
    await server.start();
    await checkInterface(server.url);
  } finally {
    await server.cleanUp();
  }
}
