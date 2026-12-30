import { afterEach, vi } from 'vitest'

// jsdom has the dialog element, but not its methods.
HTMLDialogElement.prototype.showModal = function () { this.open = true }
HTMLDialogElement.prototype.close = function () { this.open = false; this.dispatchEvent(new Event('close')) }
afterEach(() => { document.body.replaceChildren(); vi.restoreAllMocks() })
