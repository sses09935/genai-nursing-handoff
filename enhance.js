// Only bootstraps the generated WASM bindings. Interaction code lives in web/src.
import init from './handoff_web.js';
// 後台選單比視窗長時，打開頁面後把目前這一項放在中間，上一項和下一項也看得到。
const side = document.querySelector('.o-side'), here = side?.querySelector('[aria-current]');
if (here) side.scrollTop += here.getBoundingClientRect().top - side.clientHeight / 2;
await init();
