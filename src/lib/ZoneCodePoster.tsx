import { isTauri } from '@tauri-apps/api/core';
import { call, message } from './api';
import { Icon } from './ui';

const website = 'https://code.hlwidc.com/';
const poster = new URL('../assets/zonecode.webp', import.meta.url).href;

export function ZoneCodePoster({ notify }: { notify: (text: string) => void }) {
  return (
    <a
      className="zonecode-poster"
      href={website}
      target="_blank"
      rel="noopener noreferrer"
      title={`在浏览器中打开 ZoneCode 官网 · ${website}`}
      draggable={false}
      onClick={(event) => {
        if (!isTauri()) return;
        event.preventDefault();
        void call('open_zonecode').catch((error) => notify(message(error)));
      }}
    >
      <img
        src={poster}
        alt="ZoneCode AI 编程助手：内存占用小，支持凭据管理和 WAP、APP、小程序远程访问"
        draggable={false}
      />
      <span>广告 <Icon name="external" size={11} /></span>
    </a>
  );
}
