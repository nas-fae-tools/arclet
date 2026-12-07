// 两个 WebView 按同一原生时间戳绘制，阶梯末端和机器人变形同时发生。
const cloudMotion = (() => {
  const uplinkEnd = 280, downlinkEnd = 600, end = 920, durationScale = 1.36;
  const absorbStart = uplinkEnd - 35, absorbDuration = 82;
  const clamp = value => Math.max(0, Math.min(1, value));
  const ease = value => {
    const t = clamp(value);
    return t * t * (3 - 2 * t);
  };
  function sample(start, fade, now) {
    const time = Math.max(0, (fade ?? now) - start) / durationScale;
    const opacity = fade === null ? 1 : 1 - clamp((now - fade) / 120);
    if (time >= end || opacity <= 0) return null;
    const descending = time >= uplinkEnd;
    const step = descending ? (time - uplinkEnd - 42) / 278 * 7 : Math.min(6.99, (time - 20) / 222 * 7);
    const open = ease((time - uplinkEnd - 42) / 260) * (1 - ease((time - downlinkEnd - 155) / 165));
    const finish = ease((time - downlinkEnd) / 45) * (1 - ease((time - downlinkEnd - 165) / 155));
    const absorbProgress = clamp((time - absorbStart) / absorbDuration);
    return {
      absorbProgress,
      time, opacity, descending, step, open, finish,
      pose: ease(time / 90) * (1 - ease((time - downlinkEnd - 175) / 145)) * opacity,
      charge: descending ? clamp(step / 7) : ease(time / 100) * .55,
      cloudLight: Math.max(0, 1 - Math.abs(time - uplinkEnd - 12) / 80),
    };
  }
  return { sample, uplinkEnd, downlinkEnd, durationScale, absorbStart, absorbDuration };
})();
