// Ordinary keys use at most 64 KiB. A single size-checked paste occupies one
// slot: the SSH writer, not the WebView, splits it after checking the active tab.
const LIMIT = 64 * 1024;
const FRAME = 4096;
type Chunk = { bytes: Uint8Array; offset: number };

export function inputQueue(
  send: (data: Uint8Array | string) => Promise<void>,
  warn: (text: string) => void,
  sendingPaste: (sending: boolean) => void,
) {
  const queue: (Chunk | string)[] = [];
  let running = false;
  let closed = false;
  let buffered = 0;
  let hasPaste = false;
  const busy = () => warn('终端输入队列已满，本次输入未发送，请稍后重试');
  function setPaste(value: boolean) {
    if (hasPaste === value) return;
    hasPaste = value;
    sendingPaste(value);
  }
  async function pump() {
    if (running || closed) return;
    running = true;
    try {
      while (!closed && queue.length) {
        const next = queue[0];
        if (typeof next === 'string') {
          await send(next);
          queue.shift();
          setPaste(false);
        } else {
          const bytes = next.bytes.subarray(next.offset, next.offset + FRAME);
          await send(bytes);
          next.offset += bytes.length;
          buffered -= bytes.length;
          if (next.offset === next.bytes.length) queue.shift();
        }
      }
    } catch {
      if (!closed) warn('终端写入失败，已停止发送剩余输入，不会自动重发');
      queue.length = 0;
      setPaste(false);
      buffered = 0;
    } finally { running = false; }
  }
  return {
    write(bytes: Uint8Array) {
      if (closed || !bytes.length) return;
      if (buffered + bytes.length > LIMIT) return busy();
      buffered += bytes.length;
      queue.push({ bytes, offset: 0 });
      void pump();
    },
    paste(text: string) {
      if (closed || !text) return;
      if (hasPaste) return warn('请等待上一次粘贴发送完成，本次粘贴未发送');
      setPaste(true);
      queue.push(text);
      void pump();
    },
    close() {
      closed = true;
      queue.length = 0;
      setPaste(false);
    },
  };
}
