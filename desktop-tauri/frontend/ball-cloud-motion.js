// 三个 WebView 共用同一起点和周期，光片、云朵吸收和机器人变形不会漂移。
const cloudMotion = (() => {
  const uplinkEnd = 280, downlinkEnd = 600, end = 920, durationScale = 1.36;
  // 动作完成后短暂停顿，持续悬停时降低闪动频率，各窗口仍共用同一时钟。
  const cycleDuration = end * durationScale + 900;
  const absorbStart = uplinkEnd - 35, absorbDuration = 82;
  const clamp = value => Math.max(0, Math.min(1, value));
  const ease = value => {
    const t = clamp(value);
    return t * t * (3 - 2 * t);
  };
  function sample(start, now) {
    const time = Math.max(0, now - start) % cycleDuration / durationScale;
    const descending = time >= uplinkEnd;
    const step = descending ? (time - uplinkEnd - 42) / 278 * 7 : Math.min(6.99, (time - 20) / 222 * 7);
    const open = ease((time - uplinkEnd - 42) / 260) * (1 - ease((time - downlinkEnd - 155) / 165));
    const finish = ease((time - downlinkEnd) / 45) * (1 - ease((time - downlinkEnd - 165) / 155));
    const absorbProgress = clamp((time - absorbStart) / absorbDuration);
    return {
      absorbProgress,
      time, descending, step, open, finish,
      pose: ease(time / 90) * (1 - ease((time - downlinkEnd - 175) / 145)),
      charge: descending ? clamp(step / 7) : ease(time / 100) * .55,
      cloudLight: Math.max(0, 1 - Math.abs(time - uplinkEnd - 12) / 80),
    };
  }
  return { sample, uplinkEnd, downlinkEnd, durationScale, cycleDuration, absorbStart, absorbDuration };
})();
