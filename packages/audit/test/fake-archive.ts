/** A minimal stand-in for the R2 binding: keeps put() bodies in memory by key. */
export class FakeArchive {
  objects = new Map<string, Uint8Array>();

  async put(key: string, body: Uint8Array): Promise<void> {
    this.objects.set(key, body);
  }
}
