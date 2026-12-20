'use strict';

function dutyRow(person, upcoming = false) {
  const row = document.createElement('div');
  row.className = 'duty-person';
  row.setAttribute('role', 'listitem');
  const left = document.createElement('span');
  left.className = 'duty-identity';
  const name = document.createElement(person.own ? 'strong' : 'span');
  name.textContent = person.name;
  const detail = document.createElement('span');
  detail.className = 'duty-shift';
  detail.textContent = ' · ' + person.shift + (upcoming || person.online ? '' : person.online === false ? ' · 离线' : ' · 状态未知');
  left.title = person.name + detail.textContent;
  left.append(name, detail);
  const count = document.createElement('span');
  count.textContent = upcoming ? person.starts : person.count ?? '—';
  if (upcoming) row.classList.add('upcoming-person');
  row.append(left, count);
  return row;
}
