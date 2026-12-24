// Channels to other plugins' backends (plan API-35): ordered text in both
// directions between two plugins that an extension point connects.
//
// Contract: contract/v1/README.md, "Plugin channels".

import { HOST_METHODS } from './protocol.mjs';

/** The session's channels. `transport` is `{ request(method, params), post(method, params) }`. */
export class ChannelRegistry {
  #transport;
  /** Open channels by ID: `{ texts, waiters, closed, claimed }`. */
  #open = new Map();
  /** Channels that ended before they were claimed. */
  #ended = new Map();
  /** The session ended: nothing would end a channel claimed from now on. */
  #over = false;

  constructor(transport) {
    this.#transport = transport;
  }

  /**
   * The open channel's inbox. Text can arrive before the code that opened the
   * channel has seen the answer, so the first use makes it.
   */
  #inbox(channelID) {
    let inbox = this.#open.get(channelID);
    if (!inbox) {
      inbox = { texts: [], waiters: [], closed: null, claimed: false };
      this.#open.set(channelID, inbox);
    }
    return inbox;
  }

  receive(channelID, text) {
    const inbox = this.#inbox(channelID);
    const waiter = inbox.waiters.shift();
    if (waiter) waiter(text);
    else inbox.texts.push(text);
  }

  end(channelID, { code, message }) {
    const inbox = this.#inbox(channelID);
    inbox.closed = Object.freeze({ code, message });
    for (const waiter of inbox.waiters.splice(0)) waiter(null);
    this.#open.delete(channelID);
    if (!inbox.claimed) this.#ended.set(channelID, inbox);
  }

  /** The channel an `open` answer or a `didOpen` names. */
  claim({ channelID, pluginID, point, version }) {
    let inbox = this.#ended.get(channelID);
    this.#ended.delete(channelID);
    if (!inbox) {
      inbox = this.#inbox(channelID);
      inbox.claimed = true;
      if (this.#over) this.end(channelID, SESSION_ENDED);
    }
    return new PluginChannel(this.#transport, inbox, { channelID, pluginID, point, version });
  }

  /** Ends every channel with the session. */
  close() {
    this.#over = true;
    for (const channelID of [...this.#open.keys()]) this.end(channelID, SESSION_ENDED);
  }
}

const SESSION_ENDED = Object.freeze({ code: 'sdk.session.closed', message: 'The session ended.' });

/** One open channel to another plugin's backend. */
class PluginChannel {
  #transport;
  #inbox;
  #channelID;
  #closing = false;

  constructor(transport, inbox, { channelID, pluginID, point, version }) {
    this.#transport = transport;
    this.#inbox = inbox;
    this.#channelID = channelID;
    this.pluginID = pluginID;
    this.point = point;
    this.version = version;
    Object.freeze(this);
  }

  /** Why the channel ended, `{ code, message }`, or null while it is open. */
  get closed() {
    return this.#inbox.closed;
  }

  /**
   * Sends one message of at most 16 MiB of text. It resolves once the other
   * backend's input took it, so awaiting it paces a sender to its receiver.
   */
  async send(text) {
    await this.#transport.request(HOST_METHODS.channelsSend, { channelID: this.#channelID, text });
  }

  /**
   * The next message, or null once the channel ended and everything sent
   * before that was read.
   */
  receive({ signal } = {}) {
    if (signal?.aborted) return Promise.reject(signal.reason);
    const { texts, waiters, closed } = this.#inbox;
    if (texts.length > 0) return Promise.resolve(texts.shift());
    if (closed) return Promise.resolve(null);
    return new Promise((resolve, reject) => {
      const waiter = (text) => {
        signal?.removeEventListener('abort', onAbort);
        resolve(text);
      };
      const onAbort = () => {
        waiters.splice(waiters.indexOf(waiter), 1);
        reject(signal.reason);
      };
      signal?.addEventListener('abort', onAbort, { once: true });
      waiters.push(waiter);
    });
  }

  /** The messages until the channel ends. Leaving the loop does not close it. */
  async *[Symbol.asyncIterator]() {
    for (let text = await this.receive(); text !== null; text = await this.receive()) yield text;
  }

  /**
   * Ends the channel in both directions, without waiting. Messages already
   * sent still arrive, here and at the other end.
   */
  close() {
    if (this.#closing || this.#inbox.closed) return;
    this.#closing = true;
    this.#transport.post(HOST_METHODS.channelsClose, { channelID: this.#channelID });
  }
}
