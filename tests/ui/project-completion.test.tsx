// 프로젝트 목록의 완료율과 자료 오류 처리 흐름을 검증합니다.
import {act, render, screen, within} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {describe, expect, it} from 'vitest';
import App from '../../src/App';
import type {Monitor, ProjectProgress} from '../../src/contracts';
import {dashboardFixture, knowledgeFixture} from './knowledge-fixture';

async function renderProjects(overrides: Partial<ProjectProgress>[]) {
 const api = dashboardFixture();
 const snapshot = await api.snapshot();
 let registry = await api.registry();
 const [sample] = snapshot.projects;
 let projects = overrides.map((project, index) => ({
  ...sample, id: 'progress-' + index, name: '진행 프로젝트 ' + (index + 1), ...project,
 }));
 let onDashboardUpdate: ((value: unknown) => void) | undefined;
 api.snapshot = async () => ({...snapshot, registryRevision: registry.revision, projects});
 api.registry = async () => registry;
 api.subscribe = async (event, listener) => {
  if (event === 'dashboard-updated') onDashboardUpdate = listener;
  return () => {};
 };
 const knowledge = knowledgeFixture().api;
 render(<App api={api} knowledge={knowledge}/>);
 const row = (index = 1, action = '일별 진행현황 보기') => screen.getByRole('button', {name: '진행 프로젝트 ' + index + ' ' + action});
 await screen.findByRole('button', {name: '진행 프로젝트 1 일별 진행현황 보기'});
 return {
  row,
  async update(changes: Partial<ProjectProgress>, monitors?: Monitor[]) {
   if (monitors) registry = {...registry, revision: registry.revision + 1, monitors};
   projects = [{...projects[0], ...changes}, ...projects.slice(1)];
   await act(async () => onDashboardUpdate?.(undefined));
  },
 };
}

describe('프로젝트 완료율', () => {
 it('shows separate percentages beside the three-part bar on both lists', async () => {
  const {row} = await renderProjects([{
   total: 28, verified: 13, reportedComplete: 7, inProgress: 3, blocked: 1,
   trackingBasis: '팀 체크리스트',
  }]);
  const check = (button: HTMLElement) => {
   expect(within(button).getByText('71%').parentElement).toHaveTextContent('완료 71%');
   expect(within(button).getByText('10%').parentElement).toHaveTextContent('진행중 10%');
   expect(within(button).getByText('완료 20 / 28개')).toBeVisible();
   expect(within(button).getByText('진행 중 3')).toBeVisible();
   expect(within(button).getByText('막힘 1')).toBeVisible();
   expect(button).toHaveAccessibleDescription(/완료율 71%, 진행 중 10%, 전체 28개 중 20개 완료, 검증 완료 13개/);
   const segments = [...button.querySelectorAll<HTMLElement>('.progress-track > span')];
   expect(segments.map(segment => parseFloat(segment.style.width))).toEqual([
    expect.closeTo(46.43, 2), 25, expect.closeTo(10.71, 2),
   ]);
   expect(segments[2].style.backgroundColor).toBe('rgb(90, 210, 160)');
  };
  check(row());
  await userEvent.setup().click(screen.getByRole('button', {name: '전체 보기'}));
  check(row(1, '상세 열기'));
 });

 it('distinguishes empty and inconsistent counts from real completion values', async () => {
  const {row} = await renderProjects([
   {total: 22, inProgress: 4},
   {total: 300, reportedComplete: 1},
   {total: 100, verified: 29},
   {total: 1000, verified: 999},
   {total: 4, reportedComplete: 4},
   {total: 0},
   {total: 4, verified: 3, reportedComplete: 3},
   {total: 9007199254740944, verified: 9007199254740944},
   {total: 9007199254740990, verified: 9007199254740989},
   {total: 4, verified: 3, inProgress: 2},
   {total: 300, inProgress: 1},
  ]);
  const labels = ['0%', '<1%', '29%', '99%', '100%', '—', '—', '100%', '99%', '—', '<1%'];
  labels.forEach((label, index) => expect(within(row(index + 1)).getByText(label)).toBeVisible());
  expect(within(row(6)).getByText('집계할 작업 없음')).toBeVisible();
  expect(within(row(7)).getByText('집계 확인 필요')).toBeVisible();
  expect(within(row(1)).getByText('18%').parentElement).toHaveTextContent('진행중 18%');
  expect(within(row(10)).getByText('집계 확인 필요')).toBeVisible();
  expect(within(row(11)).getByText('<1%').parentElement).toHaveTextContent('진행중 <1%');
 });

 it('changes the bar segments when verification is added and updates the total after a basis change', async () => {
  const {row, update} = await renderProjects([{
   total: 4, verified: 1, reportedComplete: 1, progressMode: 'managed',
   progressBasisId: 'development', progressBasisVersion: 1, trackingBasis: '개발 원장',
  }]);
  expect(within(row()).getByText('50%')).toBeVisible();
  await update({verified: 2, reportedComplete: 0});
  expect(within(row()).getByText('50%')).toBeVisible();
  expect(within(row()).getByText('검증 완료 2')).toBeVisible();
  expect(row().querySelector('.progress-track > span')).toHaveStyle({width: '50%'});
  await update({total: 5, verified: 1, progressBasisId: 'uat', trackingBasis: '실기 확인표'});
  expect(within(row()).getByText('20%')).toBeVisible();
  await userEvent.setup().click(screen.getByRole('button',{name:'전체 보기'}));
  expect(within(row(1, '상세 열기')).getByText('실기 확인표')).toBeVisible();
 });

 it('retains only a matching confirmed value through a read error and clears it on recovery', async () => {
  const {row, update} = await renderProjects([
   {total: 4, verified: 2, trackingBasis: '공식 체크리스트', progressBasisVersion: 1},
   {total: 1, verified: 1, sourceErrors: ['자료를 읽을 수 없습니다.']},
  ]);
  expect(within(row()).getByText('50%')).toBeVisible();
  expect(within(row(2)).getByText('자료 확인 실패')).toBeVisible();
  expect(within(row(2)).getByText('—')).toBeVisible();
  await update({total: 1, verified: 1, sourceErrors: ['자료를 읽을 수 없습니다.']});
  expect(within(row()).getByText('50%')).toBeVisible();
  expect(within(row()).getByText('마지막 확인값')).toBeVisible();
  await update({progressBasisVersion: 2});
  expect(within(row()).getByText('—')).toBeVisible();
  expect(within(row()).queryByText('마지막 확인값')).not.toBeInTheDocument();
  await update({sourceErrors: [], total: 4});
  expect(within(row()).getByText('25%')).toBeVisible();
  expect(within(row()).queryByText('자료 확인 실패')).not.toBeInTheDocument();
 });

 it('ignores an unrelated monitor change and rejects a confirmed value after the project source changes', async () => {
  const {row, update} = await renderProjects([{total: 4, verified: 2}]);
  const failed = {total: 1, verified: 1, sourceErrors: ['자료를 읽을 수 없습니다.']};
  const monitor: Monitor = {id: 'checklist', name: '체크리스트', kind: 'checklist', source: 'tasks.md', projectId: 'other', enabled: true};
  await update(failed, [monitor]);
  expect(within(row()).getByText('50%')).toBeVisible();
  expect(within(row()).getByText('마지막 확인값')).toBeVisible();
  await update(failed, [{...monitor, projectId: 'progress-0'}]);
  expect(within(row()).getByText('—')).toBeVisible();
  expect(row()).toHaveAccessibleDescription(/자료 확인 실패$/);
 });

 it('shows the applied managed percentage while the source is stale or has unapplied changes', async () => {
  const {row, update} = await renderProjects([{
   total: 5, verified: 2, progressMode: 'managed', trackingBasis: '공식 개발 원장',
   sourceFreshness: 'unappliedChange',
  }]);
  expect(within(row()).getByText('40%')).toBeVisible();
  expect(within(row()).getByText('원문 변경 미반영')).toBeVisible();
  await update({sourceFreshness: 'stale'});
  expect(within(row()).getByText('40%')).toBeVisible();
  expect(within(row()).getByText('원문 확인 필요')).toBeVisible();
  await update({sourceFreshness: 'unlinked'});
  expect(within(row()).getByText('40%')).toBeVisible();
  expect(within(row()).queryByText('원문 확인 필요')).not.toBeInTheDocument();
 });
});
