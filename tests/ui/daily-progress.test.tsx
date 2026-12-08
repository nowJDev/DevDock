// 일별 프로젝트 진행 값과 차트의 표 대체 경로를 검사합니다.
import {render, screen, waitFor, within} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {beforeEach, describe, expect, it, vi} from 'vitest';
import DailyProgressChart from '../../src/components/charts/DailyProgressChart';
import {dailyProgressRows} from '../../src/components/charts/dailyProgress';
import type {DailyProgressPoint} from '../../src/contracts';

const chart = vi.hoisted(() => ({
  init: vi.fn(),
  setOption: vi.fn(),
  dispose: vi.fn(),
  resize: vi.fn(),
  on: vi.fn(),
}));
vi.mock('echarts/core', () => ({init: chart.init, use: vi.fn()}));
vi.mock('echarts/charts', () => ({LineChart: vi.fn()}));
vi.mock('echarts/components', () => ({
  GridComponent: vi.fn(),
  TooltipComponent: vi.fn(),
  LegendComponent: vi.fn(),
}));
vi.mock('echarts/renderers', () => ({CanvasRenderer: vi.fn()}));

function point(date: string, values: Partial<DailyProgressPoint> = {}): DailyProgressPoint {
  return {
    projectId: 'devdock',
    date,
    at: date + 'T12:00:00+09:00',
    total: 4,
    verified: 1,
    reportedComplete: 2,
    ...values,
  };
}

const today = '2026-03-10';

beforeEach(() => {
  vi.resetAllMocks();
  chart.init.mockReturnValue(chart);
});

describe('daily progress rows', () => {
  it('builds an ascending seven-day calendar through today and keeps unobserved dates null', () => {
    const first = point('2026-03-04', {total: 0, verified: 0, reportedComplete: 0});
    const last = point(today, {at: '2026-03-10T00:15:00+09:00', total: 7});
    expect(dailyProgressRows([point('2026-03-11'), last, point('2026-03-03'), first], 7, today)).toEqual([
      {date: '2026-03-04', point: first},
      {date: '2026-03-05', point: null},
      {date: '2026-03-06', point: null},
      {date: '2026-03-07', point: null},
      {date: '2026-03-08', point: null},
      {date: '2026-03-09', point: null},
      {date: today, point: last},
    ]);
  });

  it('uses the latest absolute collection time and leaves a single sample on its supplied date', () => {
    const latest = point(today, {
      at: '2026-03-10T01:00:00-08:00',
      total: 9,
      sourceCapturedAt: '2026-03-10T00:00:00+09:00',
    });
    const earlier = point(today, {
      at: '2026-03-10T22:15:00+14:00',
      sourceCapturedAt: '2026-03-10T20:00:00+09:00',
    });
    const rows = dailyProgressRows([latest, earlier], 30, today);
    expect(rows).toHaveLength(30);
    expect(rows?.[0]).toEqual({date: '2026-02-09', point: null});
    expect(rows?.filter(row => row.point)).toEqual([{date: today, point: latest}]);
  });

  it('preserves submillisecond ordering from RFC 3339 collection times', () => {
    const earlier = point(today, {at: '2026-03-10T10:00:00.123456+09:00'});
    const latest = point(today, {at: '2026-03-10T01:00:00.123456001Z', total: 5});
    expect(dailyProgressRows([earlier, latest], 7, today)?.at(-1)?.point).toEqual(latest);
  });
});

describe('DailyProgressChart', () => {
  it('lets keyboard users compare overlapping values by date and toggle individual series', async () => {
    const user = userEvent.setup();
    const points = [
      point('2026-03-09', {verified: 0, reportedComplete: 0}),
      point(today, {verified: 1, reportedComplete: 1, inProgress: 1}),
    ];
    const {rerender} = render(<DailyProgressChart points={points} days={7} today={today} projectName="DevDock"/>);
    const legend = screen.getByRole('group', {name: '차트 계열'});
    const verified = within(legend).getByRole('button', {name: '검증 완료'});
    expect(verified).toHaveAttribute('aria-pressed', 'true');
    verified.focus();
    await user.keyboard('{Enter}');
    expect(verified).toHaveAttribute('aria-pressed', 'false');
    const comparison = screen.getByRole('region', {name: '선택한 날짜 진행 수치'});
    expect(within(comparison).getAllByRole('definition').map(value => value.textContent)).toEqual(['4', '1', '1', '1']);
    expect(comparison).toHaveTextContent(today);
    await waitFor(() => expect(chart.setOption).toHaveBeenCalled());
    const formatter = chart.setOption.mock.lastCall?.[0].tooltip.formatter;
    expect(formatter([{dataIndex: 6}])).toBe(
      today + '\n전체 작업 4\n검증 완료 1\n미검증 완료 보고 1\n진행 중 1',
    );

    await user.click(screen.getByText('일별 데이터 표'));
    within(screen.getByRole('table')).getByRole('button', {name: '2026-03-09 수치 보기'}).focus();
    await user.keyboard('{Enter}');
    expect(comparison).toHaveTextContent('2026-03-09');
    expect(within(comparison).getAllByRole('definition').map(value => value.textContent)).toEqual(['4', '0', '0', '미기록']);

    rerender(<DailyProgressChart points={points} days={30} today={today} projectName="DevDock"/>);
    expect(screen.getByRole('table')).toBeVisible();
    expect(comparison).toHaveTextContent('2026-03-09');
    expect(verified).toHaveAttribute('aria-pressed', 'false');
  });

  it('joins recorded points without filling gaps in the chart or the keyboard-accessible table', async () => {
    const user = userEvent.setup();
    const first = point('2026-03-04', {total: 0, verified: 0, reportedComplete: 0});
    const latest = point(today, {
      at: '2026-03-10T01:00:00+09:00',
      total: 7,
      verified: 3,
      reportedComplete: 2,
      inProgress: 1,
    });
    const points = [point('2026-02-09'), first, point(today, {at: '2026-03-10T00:00:00+09:00'}), latest];
    const {rerender} = render(<DailyProgressChart points={points} days={7} today={today} projectName="DevDock"/>);

    expect(screen.getByRole('img', {name: '프로젝트 일별 진행현황 차트'})).toBeInTheDocument();
    await waitFor(() => expect(chart.setOption).toHaveBeenCalledWith(expect.objectContaining({
      animation: false,
      xAxis: expect.objectContaining({
        type: 'category',
        data: ['2026-03-04', '2026-03-05', '2026-03-06', '2026-03-07', '2026-03-08', '2026-03-09', today],
      }),
      series: [
        expect.objectContaining({name: '전체 작업', connectNulls: true, data: [0, null, null, null, null, null, 7]}),
        expect.objectContaining({name: '검증 완료', connectNulls: true, data: [0, null, null, null, null, null, 3]}),
        expect.objectContaining({name: '미검증 완료 보고', connectNulls: true, data: [0, null, null, null, null, null, 2]}),
        expect.objectContaining({name: '진행 중', connectNulls: true, data: [null, null, null, null, null, null, 1]}),
      ],
    })));
    expect(chart.setOption.mock.lastCall?.[0].tooltip.formatter([{dataIndex: 1}])).toBe('2026-03-05\n미수집');

    for (const label of ['전체 작업', '검증 완료', '미검증 완료 보고', '진행 중']) {
      await user.tab();
      expect(within(screen.getByRole('group', {name: '차트 계열'})).getByRole('button', {name: label})).toHaveFocus();
    }
    await user.tab();
    expect(screen.getByText('일별 데이터 표')).toHaveFocus();
    await user.keyboard('{Enter}');
    const table = screen.getByRole('table', {name: 'DevDock 일별 진행현황'});
    expect(within(table).getAllByRole('row')).toHaveLength(8);
    expect(within(table).getAllByRole('columnheader').map(header => header.textContent)).toEqual([
      '날짜', '전체 작업', '검증 완료', '미검증 완료 보고', '진행 중', '마지막 수집 시각', '집계 기준', '자료 기준',
    ]);
    const firstRow = within(table).getByRole('row', {name: /2026-03-04/});
    expect(within(firstRow).getAllByRole('cell').map(cell => cell.textContent).slice(0, 4)).toEqual(['0', '0', '0', '미기록']);
    const missing = within(table).getByRole('row', {name: /2026-03-05/});
    expect(within(missing).getByText('미수집')).toBeInTheDocument();
    expect(within(missing).queryByText('0')).toBeNull();
    const lastRow = within(table).getByRole('row', {name: /^2026-03-10/});
    expect(within(lastRow).getAllByRole('cell').map(cell => cell.textContent).slice(0, 4)).toEqual(['7', '3', '2', '1']);
    expect(lastRow.querySelector('time')).toHaveAttribute('datetime', latest.at);

    rerender(<DailyProgressChart points={points} days={30} today={today} projectName="DevDock"/>);
    expect(within(table).getAllByRole('row')).toHaveLength(31);
    expect(within(table).getByRole('row', {name: /2026-02-09/})).toBeInTheDocument();
    await waitFor(() => expect(chart.setOption).toHaveBeenCalledTimes(2));
    expect(chart.dispose).not.toHaveBeenCalled();
  });

  it('updates an existing ECharts instance without resetting a hidden legend series', async () => {
    const user = userEvent.setup();
    const echarts = await vi.importActual<typeof import('echarts')>('echarts');
    echarts.setPlatformAPI({measureText: text => ({width: text.length * 8})});
    const instances: ReturnType<typeof echarts.init>[] = [];
    chart.init.mockImplementation(() => {
      const instance = echarts.init(null, undefined, {renderer: 'svg', ssr: true, width: 640, height: 260});
      instances.push(instance);
      return instance;
    });

    const {rerender, unmount} = render(
      <DailyProgressChart points={[point(today)]} days={7} today={today} projectName="DevDock"/>,
    );
    const totalSeries = (count: number) => ({
      series: expect.arrayContaining([
        expect.objectContaining({name: '전체 작업', data: [null, null, null, null, null, null, count]}),
      ]),
    });
    await waitFor(() => expect(instances[0]?.getOption()).toMatchObject(totalSeries(4)));
    const instance = instances[0];
    await user.click(within(screen.getByRole('group', {name: '차트 계열'})).getByRole('button', {name: '미검증 완료 보고'}));
    const hiddenLegend = {legend: [{selected: {'미검증 완료 보고': false}}]};
    expect(instance.getOption()).toMatchObject(hiddenLegend);

    rerender(<DailyProgressChart points={[point(today, {total: 9})]} days={7} today={today} projectName="DevDock"/>);
    await waitFor(() => expect(instances.at(-1)?.getOption()).toMatchObject(totalSeries(9)));
    expect(chart.init).toHaveBeenCalledTimes(1);
    expect(instance.getOption()).toMatchObject(hiddenLegend);
    expect(instance.isDisposed()).toBeFalsy();
    unmount();
    expect(instance.isDisposed()).toBe(true);
  });

  it('updates all segments under one legend and removes obsolete lines on refresh', async () => {
    const user = userEvent.setup();
    const echarts = await vi.importActual<typeof import('echarts')>('echarts');
    echarts.setPlatformAPI({measureText: text => ({width: text.length * 8})});
    const instance = echarts.init(null, undefined, {renderer: 'svg', ssr: true, width: 640, height: 260});
    chart.init.mockReturnValue(instance);
    const earlier = point('2026-03-04', {segmentId: 'earlier'});
    const middle = point('2026-03-06', {segmentId: 'earlier', total: 7});
    const latest = point(today, {segmentId: 'latest', boundary: 'scopeChanged', total: 12});
    const view = (points: DailyProgressPoint[]) => <DailyProgressChart
      points={points} days={7} today={today} projectName="DevDock"
    />;
    const {rerender} = render(view([earlier, middle]));
    await waitFor(() => expect(instance.getOption().series).toHaveLength(4));
    const legend = screen.getByRole('group', {name: '차트 계열'});
    await user.click(within(legend).getByRole('button', {name: '전체 작업'}));
    rerender(view([earlier, middle, latest]));

    const options = instance.getOption() as {series: Array<{name: string; data: Array<number | null>; connectNulls: boolean}>};
    const totalSeries = options.series.filter(series => series.name === '전체 작업');
    expect(options.series).toHaveLength(8);
    expect(totalSeries).toMatchObject([
      {connectNulls: true, data: [4, null, 7, null, null, null, null]},
      {connectNulls: true, data: [null, null, null, null, null, null, 12]},
    ]);
    expect(instance.getOption()).toMatchObject({legend: [{selected: {'전체 작업': false}}]});
    expect(within(legend).getAllByRole('button')).toHaveLength(4);

    rerender(view([earlier, middle]));
    expect(instance.getOption()).toMatchObject({legend: [{selected: {'전체 작업': false}}]});
    expect(instance.getOption().series).toHaveLength(4);
    expect(chart.init).toHaveBeenCalledTimes(1);
  });

  it('shows the same boundary, origin, revision and metrics in the chart, table and selected day', async () => {
    const user = userEvent.setup();
    const onSelectDate = vi.fn();
    const changed = '2026-03-07';
    const points = [
      point('2026-03-04', {segmentId: 'earlier', origin: 'observed', basisVersion: 1}),
      point(changed, {segmentId: 'changed', boundary: 'scopeChanged', origin: 'reconstructed', basisVersion: 2, verified: 3}),
      point(today, {segmentId: 'unknown', boundary: 'scopeUnknown', origin: 'correction', basisVersion: 0, total: 8}),
    ];
    render(<DailyProgressChart
      points={points} days={7} today={today} projectName="DevDock" provenance onSelectDate={onSelectDate}
    />);
    const figure = screen.getByRole('img', {name: '프로젝트 일별 진행현황 차트'});
    const change = '집계 범위 변경 · 전체 4개 → 4개';
    const unknown = '이전 집계 범위 확인 불가 · 전체 8개';
    expect(figure).toHaveAccessibleDescription(expect.stringContaining(changed + ' ' + change));
    expect(figure).toHaveAccessibleDescription(expect.stringContaining(today + ' ' + unknown));

    await waitFor(() => expect(chart.setOption).toHaveBeenCalled());
    const formatter = chart.setOption.mock.lastCall?.[0].tooltip.formatter;
    expect(formatter([{dataIndex: 3}])).toContain(change + '\n전체 작업 4\n검증 완료 3');
    expect(formatter([{dataIndex: 3}])).toContain('문서 복원 · 기준 v2');
    expect(formatter([{dataIndex: 6}])).toContain('명시적 보정 · 기준 미기록\n' + unknown);
    expect(formatter([{dataIndex: 1}])).toBe('2026-03-05\n미수집');

    await user.click(screen.getByText('일별 데이터 표'));
    const table = screen.getByRole('table');
    const changeRow = within(table).getByRole('row', {name: /^2026-03-07/});
    expect(changeRow).toHaveTextContent(change);
    expect(within(changeRow).getByRole('cell', {name: '문서 복원'})).toBeInTheDocument();
    expect(within(changeRow).getByRole('cell', {name: 'v2'})).toBeInTheDocument();
    expect(within(table).getByRole('row', {name: /^2026-03-10/})).toHaveTextContent(unknown);
    within(changeRow).getByRole('button', {name: changed + ' 근거 보기'}).focus();
    await user.keyboard('{Enter}');
    const selected = screen.getByRole('region', {name: '선택한 날짜 진행 수치'});
    expect(selected).toHaveTextContent(changed);
    expect(selected).toHaveTextContent('문서 복원 · 기준 v2');
    expect(selected).toHaveTextContent(change);
    expect(within(selected).getAllByRole('definition').map(value => value.textContent)).toEqual(['4', '3', '2', '미기록']);
    expect(onSelectDate).toHaveBeenLastCalledWith(changed);

    const missingDate = '2026-03-05';
    const missingRow = within(table).getByRole('row', {name: new RegExp('^' + missingDate)});
    expect(within(missingRow).getByRole('cell', {name: '미수집'})).toBeVisible();
    within(missingRow).getByRole('button', {name: missingDate + ' 근거 보기'}).focus();
    await user.keyboard('{Enter}');
    expect(onSelectDate).toHaveBeenLastCalledWith(missingDate);
    expect(selected).toHaveTextContent(missingDate);
    expect(selected).toHaveTextContent('미수집');
    expect(within(selected).queryByRole('definition')).toBeNull();
  });

  it('renders line-only metric swatches and keeps point shapes tied to the source of the record', async () => {
    const echarts = await vi.importActual<typeof import('echarts')>('echarts');
    echarts.setPlatformAPI({measureText: text => ({width: text.length * 8})});
    const instance = echarts.init(null, undefined, {renderer: 'svg', ssr: true, width: 640, height: 260});
    chart.init.mockReturnValue(instance);
    const points = [
      point('2026-03-08', {origin: 'observed', inProgress: 0}),
      point('2026-03-09', {origin: 'reconstructed', inProgress: 0}),
      point(today, {origin: 'correction', inProgress: 0}),
    ];
    render(<DailyProgressChart points={points} days={3} today={today} projectName="DevDock" provenance/>);

    await waitFor(() => expect(instance.getOption()).toMatchObject({
      series: [4, 1, 2, 0].map(value => expect.objectContaining({
        data: ['circle', 'diamond', 'triangle'].map(symbol => expect.objectContaining({value, symbol})),
      })),
    }));
    const legend = screen.getByRole('group', {name: '차트 계열'});
    const visibleSwatches = [...legend.querySelectorAll('[data-line]')];
    expect(visibleSwatches.map(swatch => swatch.getAttribute('data-line'))).toEqual(['solid', 'dashed', 'dotted', 'dash-dot']);
    expect(visibleSwatches.map(swatch => (swatch as HTMLElement).style.getPropertyValue('--series-color')))
      .toEqual(['#A7B5C9', '#62B5FF', '#FFB454', '#5AD2A0']);
  });

  it('shows historical collection bases and warns only when known bases differ in the selected period', async () => {
    const user = userEvent.setup();
    const samplePoints = [
      point('2026-02-09', {total: 2, trackingBasis: '기능 단위', sourceCapturedAt: '2026-02-08'}),
      point('2026-03-04', {trackingBasis: null, sourceCapturedAt: null}),
      point(today, {total: 25, trackingBasis: 'UAT 항목 단위', sourceCapturedAt: '2026-03-09T14:00:00+09:00'}),
    ];
    const {rerender} = render(
      <DailyProgressChart points={samplePoints} days={30} today={today} projectName="DevDock"/>,
    );
    const changeNote = /선택한 기간에 집계 기준이 바뀌었습니다/;
    expect(screen.getByText(changeNote)).toBeVisible();
    await user.click(screen.getByText('일별 데이터 표'));

    const table = screen.getByRole('table');
    const earlyRow = within(table).getByRole('row', {name: /^2026-02-09/});
    expect(within(earlyRow).getByRole('cell', {name: '기능 단위'})).toBeInTheDocument();
    expect(within(earlyRow).getByText('2026-02-08')).toHaveAttribute('datetime', '2026-02-08');
    const legacyRow = within(table).getByRole('row', {name: /^2026-03-04/});
    expect(within(legacyRow).getAllByRole('cell', {name: '미기록'})).toHaveLength(3);
    const lastRow = within(table).getByRole('row', {name: /^2026-03-10/});
    expect(within(lastRow).getByRole('cell', {name: 'UAT 항목 단위'})).toBeInTheDocument();
    const recordedTimes = lastRow.querySelectorAll('time');
    expect(recordedTimes[0]).toHaveAttribute('datetime', samplePoints[2].at);
    expect(recordedTimes[1]).toHaveAttribute('datetime', samplePoints[2].sourceCapturedAt);

    rerender(<DailyProgressChart points={samplePoints} days={7} today={today} projectName="DevDock"/>);
    expect(screen.queryByText(changeNote)).toBeNull();
    expect(within(table).queryByText('기능 단위')).toBeNull();
  });

  it('suppresses mixed project data when the chart has no selected project ID to resolve it', () => {
    render(<DailyProgressChart
      points={[point(today), point(today, {projectId: 'other', total: 99})]}
      days={7}
      today={today}
      projectName="DevDock"
    />);
    expect(screen.getByText('프로젝트가 다른 기록이 포함되어 표시할 수 없습니다.')).toBeInTheDocument();
    expect(screen.queryByRole('img')).toBeNull();
    expect(chart.init).not.toHaveBeenCalled();
  });

  it('shows an empty period and still exposes its unobserved dates', async () => {
    const user = userEvent.setup();
    render(<DailyProgressChart points={[]} days={7} today={today} projectName="DevDock"/>);
    expect(screen.getByText('선택한 기간에 수집한 기록이 아직 없습니다.')).toBeInTheDocument();
    expect(screen.queryByRole('img')).toBeNull();
    await user.click(screen.getByText('일별 데이터 표'));
    expect(within(screen.getByRole('table')).getAllByText('미수집')).toHaveLength(7);
    expect(chart.init).not.toHaveBeenCalled();
  });

  it('keeps the data table available when chart initialization fails', async () => {
    const user = userEvent.setup();
    chart.init.mockImplementationOnce(() => { throw new Error('chart initialization failed'); });
    render(<DailyProgressChart points={[point(today)]} days={7} today={today} projectName="DevDock"/>);
    expect(await screen.findByText('차트를 표시할 수 없습니다. 일별 데이터 표에서 확인할 수 있습니다.')).toBeInTheDocument();
    expect(screen.queryByRole('img')).toBeNull();
    await user.click(screen.getByText('일별 데이터 표'));
    const row = within(screen.getByRole('table')).getByRole('row', {name: /^2026-03-10/});
    expect(within(row).getAllByRole('cell').map(cell => cell.textContent).slice(0, 3)).toEqual(['4', '1', '2']);
  });
});
