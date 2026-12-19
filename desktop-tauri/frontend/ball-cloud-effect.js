const { listen } = window.__TAURI__.event;
const label = document.querySelector('.cloud-label');

// 仅保留悬停云朵时的文字提示「云端日志」，不再绘制光片联动动画。
listen('ball-cloud-motion', ({ payload }) => {
  if (payload.kind === 'label') {
    label.hidden = !payload.position;
    if (payload.position) {
      label.style.left = payload.position[0] * 100 + '%';
      label.style.top = payload.position[1] * 100 + '%';
    }
  } else if (payload.kind === 'clear' && payload.dismiss) {
    label.hidden = true;
  }
}).catch(console.error);
