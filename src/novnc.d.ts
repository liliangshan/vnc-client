declare module '@novnc/novnc' {
  export default class RFB extends EventTarget {
    constructor(target: HTMLElement, url: WebSocket, options?: { shared: boolean });
    scaleViewport: boolean;
    resizeSession: boolean;
    background: string;
    sendCredentials(credentials: { password: string }): void;
    sendKey(keysym: number, code: string, down?: boolean): void;
    sendCtrlAltDel(): void;
    focus(): void;
    disconnect(): void;
    clipboardPasteFrom(text: string): void;
  }
}
