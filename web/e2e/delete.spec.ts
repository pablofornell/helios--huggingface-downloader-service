import { expect, test, type Page } from '@playwright/test';
import { mock, open } from './helpers';

const FJORD = 'fjord/rerank-fjord-m';
const ORION = 'quantfield/Orion-8B-Instruct-GGUF';
const MIX = 'northwind/instruct-mix-2 (dataset)';
const rows = (page: Page) => page.getByTestId('library').getByRole('listitem');
const trash = (page: Page, name: string) => page.getByRole('button', { name: `Delete ${name} and its files` });
const announcer = (page: Page) => page.getByTestId('announcer');
const confirmed = (page: Page) => page.getByRole('alertdialog').getByRole('button', { name: 'Delete files' }).click();
const deletes = async (page: Page) => (await mock(page, (world) => world.requests)).filter((item) => item.method === 'DELETE');

test('delete says what goes, deletes the files and tells the freed size', async ({ page }) => {
  await open(page, '#/library');
  await trash(page, FJORD).click();
  const dialog = page.getByRole('alertdialog', { name: 'Delete the files from the server?' });
  await expect(dialog).toContainText(`HGDS deletes ${FJORD} from the server for good: 14 files, 16.8 GB. You cannot undo this.`);
  await expect(dialog).toContainText(`/mnt/models/${FJORD}`);
  await expect(dialog).not.toContainText('Another download');
  // The safe answer has the focus.
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(rows(page)).toHaveCount(5);
  expect(await deletes(page)).toHaveLength(0);

  await trash(page, FJORD).click();
  await confirmed(page);
  await expect(rows(page)).toHaveCount(4);
  await expect(announcer(page)).toHaveText(
    `${FJORD} is deleted. 14 files deleted, 16.8 GB. The free space can change some seconds later. Snapshots on the file server can keep the space in use.`,
  );
  expect(await deletes(page)).toMatchObject([{ path: expect.stringMatching(/^\/jobs\/job-\d+$/), query: '?files=true' }]);
  await expect(page.getByRole('heading', { name: 'Library', level: 1 })).toBeFocused();
});

test('files that another download in the folder has stay, and the page says so', async ({ page }) => {
  await open(page, '#/library', 'twice');
  await expect(rows(page)).toHaveCount(4);
  // The newest has Q8_0 and the config. The two others have the config too.
  await trash(page, ORION).first().click();
  await expect(page.getByRole('alertdialog')).toContainText('Another download uses the same folder. The files that it also has stay on the server.');
  await confirmed(page);
  await expect(announcer(page)).toContainText('1 file deleted, 8.54 GB. 1 file stays, because another download in this folder uses it.');
  // All files of this one are in the other too.
  await trash(page, ORION).first().click();
  await confirmed(page);
  await expect(announcer(page)).toContainText('No files were deleted. 2 files stay, because another download in this folder uses them.');
  await expect(announcer(page)).not.toContainText('free space');
  // Now it is the only one.
  await trash(page, ORION).click();
  await expect(page.getByRole('alertdialog')).not.toContainText('Another download');
});

for (const width of [360, 768, 1280]) {
  test(`while it runs the row says so and keeps its size at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await open(page, '#/library', 'preview');
    await mock(page, (world) => world.work('DELETE /jobs/job-1'));
    const row = rows(page).first();
    const before = await row.boundingBox();
    await trash(page, MIX).focus();
    await page.keyboard.press('Enter');
    await confirmed(page);

    const busy = row.getByRole('button', { name: `Deleting ${MIX}` });
    await expect(busy).toBeFocused();
    await expect(busy).toHaveAttribute('aria-disabled', 'true');
    await expect(row).toHaveAttribute('aria-busy', 'true');
    await expect(row.getByText('Deleting', { exact: true })).toBeVisible();
    await expect(row.getByTestId('row-actions').getByRole('link')).toHaveCount(0);
    await expect(row.getByTestId('row-actions').getByRole('button')).toHaveCount(1);
    expect((await row.boundingBox())!.height).toBe(before!.height);
    // A second click does nothing. The other rows still work.
    await busy.click({ force: true });
    await expect(page.getByRole('alertdialog')).toHaveCount(0);
    await expect(rows(page).nth(1).getByTestId('row-actions').getByRole('button')).toHaveCount(3);
    // The work is still shown after a visit to another page.
    await page.evaluate(() => (location.hash = '#/settings'));
    await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible();
    await page.evaluate(() => (location.hash = '#/library'));
    await expect(busy).toBeVisible();

    await mock(page, (world) => world.finish('DELETE /jobs/job-1'));
    await expect(rows(page)).toHaveCount(7);
    await expect(announcer(page)).toContainText(`${MIX} is deleted`);
  });
}

test('an error shows the reason of the server, and the user can try again', async ({ page }) => {
  await open(page, '#/library', 'delete-fail');
  await trash(page, FJORD).click();
  await confirmed(page);
  // `storage_unavailable` has other causes than a lost share, so its usual text would be wrong.
  const failed = page.getByRole('alertdialog', { name: 'The files were not deleted' });
  await expect(failed).toContainText(`Cannot delete the files: Permission denied (os error 13). ${FJORD} stays in the library, so you can try again.`);
  await expect(page.getByText('is not reachable')).toHaveCount(0);
  await expect(failed.getByRole('button', { name: 'Keep' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(failed).toHaveCount(0);
  await expect(rows(page)).toHaveCount(5);
  await expect(trash(page, FJORD)).toBeFocused();
  await mock(page, (world) => world.fail('delete', false));
  await page.keyboard.press('Enter');
  await confirmed(page);
  await expect(rows(page)).toHaveCount(4);
});

test('when the storage is gone for good, the entry can go without the files', async ({ page }) => {
  await open(page, '#/library', 'delete-fail');
  await trash(page, FJORD).click();
  await confirmed(page);
  await page.getByRole('alertdialog', { name: 'The files were not deleted' }).getByRole('button', { name: 'Remove only the entry' }).click();
  await expect(rows(page)).toHaveCount(4);
  await expect(announcer(page)).toContainText(`${FJORD} is removed from the library. Its files were not deleted.`);
  expect((await deletes(page)).map((item) => item.query)).toEqual(['?files=true', undefined]);
});

test('a lost answer: the list tells if it was deleted', async ({ page }) => {
  await open(page, '#/library', 'preview');
  await expect(rows(page)).toHaveCount(8);
  await mock(page, (world) => world.lose('DELETE /jobs/job-1'));
  await trash(page, MIX).click();
  await confirmed(page);
  await expect(announcer(page)).toHaveText(`${MIX} is deleted`);
  await expect(rows(page)).toHaveCount(7);
});

test('an entry that someone else removed leaves the list', async ({ page }) => {
  await open(page, '#/library', 'preview');
  await expect(rows(page)).toHaveCount(8);
  await mock(page, (world) => {
    world.silence(true);
    void fetch('/api/jobs/job-1', { method: 'DELETE' });
  });
  await expect.poll(async () => (await deletes(page)).length).toBe(1);
  await trash(page, MIX).click();
  await confirmed(page);
  await expect(announcer(page)).toHaveText(`${MIX} was already removed from the library`);
  await expect(rows(page)).toHaveCount(7);
});

test('many files can take minutes, and after the limit nobody claims that it failed', async ({ page }) => {
  await page.clock.install();
  await open(page, '#/library', 'preview');
  await mock(page, (world) => world.work('DELETE /jobs/job-1'));
  await trash(page, MIX).click();
  await confirmed(page);
  const busy = page.getByRole('button', { name: `Deleting ${MIX}` });
  await page.clock.runFor(20 * 60_000);
  await expect(busy).toBeVisible();
  await page.clock.runFor(10 * 60_000 + 1000);
  await expect(announcer(page)).toContainText(`It is not clear if ${MIX} is deleted. The server took too long. The server can still be working.`);
  await expect(trash(page, MIX)).toBeVisible();
  // The server ends the work later, and the entry leaves the list.
  await mock(page, (world) => world.finish('DELETE /jobs/job-1'));
  await expect(rows(page)).toHaveCount(7);
});
