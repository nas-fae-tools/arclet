'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = selector => document.querySelector(selector);
const command = (action, height = null) => invoke('assistant_action', { action, height });
const tickets = action => invoke('ticket_request', { action, args: {} });
const pending = new Set();
let page = '', pinned = false, sequence = 0, ticketRevision = 0;
let duty = {}, dutyKey = '', dutyScroll = 0, measuredHeight = 0, measuring = 0;

function showError(error) {
  const line = $('#feedback');
  line.hidden = !error;
  line.textContent = error ? String(error) : '';
  line.toggleAttribute('data-error', Boolean(error));
  measure();
}

function renderDuty() {
  const view = duty.view || {}, people = view.people || [], next = view.upcoming || [];
  const signIn = duty.expired || !duty.username;
  const summary = view.available
    ? [view.shift, view.self_online === true ? '在线' : view.self_online === false ? '离线' : '状态未知', view.countdown].filter(Boolean).join(' · ')
    : duty.error || (duty.username ? '当前无值班' : '工单未登录');
  const text = $('#duty-summary');
  text.textContent = summary;
  if (view.badge_detail?.length) text.append(document.createElement('br'), view.badge_detail.join(' · '));
  $('#duty-fact').hidden = !view.fact;
  $('#duty-fact').textContent = view.fact || '';
  $('#pin').setAttribute('aria-pressed', String(pinned));
  $('#pin').textContent = pinned ? '取消固定' : '固定';
  $('#duty-login-row').hidden = !signIn;
  $('#duty-login').textContent = duty.expired ? '重新登录' : '登录工单';
  $('#duty-login').disabled = pending.has('ticket-login');
  const key = JSON.stringify([people,next]);
  if (key === dutyKey) return;
  dutyKey = key;
  const scroll = $('#duty-list').scrollTop;
  $('#duty-people').replaceChildren(...people.map(person => dutyRow(person)));
  $('#duty-next').replaceChildren(...next.map(person => dutyRow(person,true)));
  $('#duty-upcoming').hidden = !next.length;
  $('#duty-list').scrollTop = scroll || dutyScroll;
}

function measure() {
  if (!page || measuring) return;
  measuring = requestAnimationFrame(() => {
    measuring = 0;
    if (!page) return;
    const view = $('#duty-view');
    const list = view.querySelector('.list');
    const chrome = [...view.children].filter(el => !el.hidden && el !== list)
      .reduce((height, el) => height + el.getBoundingClientRect().height, 0);
    const height = Math.ceil(2 + $('.assistant header').getBoundingClientRect().height
      + $('#feedback').getBoundingClientRect().height + chrome + Math.min(list.scrollHeight,216));
    if (height !== measuredHeight) {
      measuredHeight = height;
      command('measure',height).catch(showError);
    }
  });
}

async function show(payload) {
  const wasOpen = Boolean(page);
  if (wasOpen) dutyScroll = $('#duty-list').scrollTop;
  page = payload?.page || '';
  pinned = Boolean(payload?.pinned);
  if (!page) {
    sequence++;
    measuredHeight = 0;
    showError('');
    return;
  }
  renderDuty();
  measure();
  if (wasOpen) return;
  $('#duty-list').scrollTop = dutyScroll;
  const generation = ++sequence, revision = ticketRevision;
  try {
    const state = await tickets('state');
    if (generation !== sequence || revision !== ticketRevision) return;
    duty = state;
    renderDuty();
    measure();
  } catch (error) {
    if (generation === sequence) showError(error);
  }
}

document.querySelectorAll('[data-command]').forEach(button => {
  button.onclick = () => command(button.dataset.command).catch(showError);
});
$('#pin').onclick = () => command('pin').catch(showError);
$('#duty-login').onclick = async () => {
  if (pending.size) return;
  pending.add('ticket-login');
  showError('');
  renderDuty();
  try { await tickets('login'); }
  catch (error) { if (String(error) !== '已取消') showError(error); }
  finally { pending.clear(); renderDuty(); measure(); }
};
document.addEventListener('keydown', event => {
  if (event.key === 'Escape') { event.preventDefault(); command('close').catch(showError); }
});
window.addEventListener('blur', () => {
  const generation = sequence;
  setTimeout(() => {
    if (page && sequence === generation && !pinned && !pending.size && !document.hasFocus()) command('blur').catch(showError);
  }, 140);
});
new ResizeObserver(measure).observe($('.assistant'));

(async () => {
  await listen('assistant-page', ({ payload }) => { void show(payload); });
  await listen('ticket-state', ({ payload }) => {
    ticketRevision++;
    duty = payload;
    if (page) { renderDuty(); measure(); }
  });
  await command('ready');
})().catch(showError);
