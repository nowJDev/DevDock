// 기준·출처를 분리한 과거 차트와 수동 갱신·동일 근거 열기를 검증한다.
import {useState} from 'react';
import {render,screen,waitFor,within,act} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {beforeEach,describe,it,expect,vi} from 'vitest';
import KnowledgeHistory from '../../src/knowledge/KnowledgeHistory';
import {historyChartPoints,rangeDays} from '../../src/knowledge/historyChart';
import type {ProjectHistory,HistoryPoint,ProjectProgressView} from '../../src/knowledge/contracts';
import type {KnowledgeApi} from '../../src/knowledge/api';
import {knowledgeFixture} from './knowledge-fixture';
import type {ProjectProgress} from '../../src/contracts';
const chart=vi.hoisted(()=>({init:vi.fn(),setOption:vi.fn(),resize:vi.fn(),dispose:vi.fn(),on:vi.fn()}));
beforeEach(()=>vi.clearAllMocks());
vi.mock('echarts/core',()=>({use:vi.fn(),init:chart.init}));
vi.mock('echarts/charts',()=>({LineChart:vi.fn()}));vi.mock('echarts/components',()=>({GridComponent:vi.fn(),TooltipComponent:vi.fn(),LegendComponent:vi.fn()}));vi.mock('echarts/renderers',()=>({CanvasRenderer:vi.fn()}));
const project:ProjectProgress={id:'p',name:'프로젝트',root:'C:/work/p',total:1,verified:0,reportedComplete:0,inProgress:1,blocked:0,updatedAt:null,currentTask:'',tasks:[]};
const legacyProgress:ProjectProgressView={projectId:'p',revision:0,mode:'legacy',basis:null,bases:[],counts:{total:0,verified:0,reportedComplete:0,inProgress:0,blocked:0},reportRatio:null,verifiedRatio:null,sourceFreshness:'unlinked'};
function HistoryFixture({api,today}:{api:KnowledgeApi;today:string}){
 const [refreshVersion,setRefreshVersion]=useState(0);
 return <KnowledgeHistory api={api} project={project} progress={legacyProgress} refreshVersion={refreshVersion} onRefresh={()=>setRefreshVersion(n=>n+1)} today={today}/>;
}
function point(date:string,origin:HistoryPoint['origin'],version=1):HistoryPoint{return {date,basisVersion:version,counts:{total:8,verified:0,reportedComplete:6,inProgress:1,blocked:0},origin,coverage:'complete',capturedAt:date+'T12:00:00Z',sourceSpans:[{versionId:'v',sha256:'hash',locator:{lines:{start:1,end:2}}}]};}
function history(points:HistoryPoint[]):ProjectHistory{return {projectId:'p',basisId:'dev',from:'2026-01-01',through:'2026-01-03',points,workEntries:[]};}
describe('근거가 있는 과거 진행 차트',()=>{
 it('keeps a date comparison and an open table while loading a different range for the same basis',async()=>{
  chart.init.mockReturnValue(chart);
  let finish!:(value:ProjectHistory)=>void;
  const first={...history([point('2026-01-01','observed',0)]),basisId:'legacy',from:'2025-12-28'};
  const f=knowledgeFixture({history:vi.fn().mockResolvedValueOnce(first).mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}))});
  const user=userEvent.setup();
  render(<HistoryFixture api={f.api} today="2026-01-03"/>);
  await user.click(await screen.findByText('일별 데이터 표'));
  const table=screen.getByRole('table');
  const canvas=screen.getByRole('img');
  await user.selectOptions(screen.getByLabelText('기준별 차트 기간'),'30');
  expect(screen.getByRole('status')).toHaveTextContent('2025-12-28 ~ 2026-01-03 표시 중');
  expect(screen.getByRole('img')).toBe(canvas);
  expect(within(table).getAllByRole('row')).toHaveLength(8);
  await act(async()=>finish({...first,from:'2025-12-05'}));
  expect(screen.getByRole('img')).toBe(canvas);
  expect(within(table).getAllByRole('row')).toHaveLength(31);
  expect(screen.getByRole('region',{name:'선택한 날짜 진행 수치'})).toHaveTextContent('2026-01-01');
 });
 it('chart_separates_basis_and_origin_and_incomplete_counts',()=>{const h=history([point('2026-01-01','observed'),point('2026-01-02','reconstructed'),point('2026-01-03','correction',2),{...point('2026-01-03','reconstructed'),coverage:'partial',counts:null}]);const values=historyChartPoints(h,1,'개발');expect(values).toHaveLength(2);expect(values.map(p=>p.origin)).toEqual(['observed','reconstructed']);expect(values.every(p=>p.basisVersion===1)).toBe(true);expect(rangeDays('2026-01-01','2026-04-30')).toBe(120);expect(rangeDays('2026-01-01','2027-01-02')).toBeNull();expect(rangeDays('2026-02-30','2026-03-01')).toBeNull();});
 it('chart_and_table_open_same_source',async()=>{chart.init.mockReturnValue(chart);const f=knowledgeFixture({history:vi.fn(async(_p,_b,from,through)=>({...history([point('2026-01-01','reconstructed',0)]),basisId:'legacy',from,through})),read:vi.fn(async()=>({versionId:'v',sha256:'hash',start:1,totalLines:2,text:'원문 업무 근거'}))}),user=userEvent.setup();render(<HistoryFixture api={f.api} today="2026-01-03"/>);await user.click(await screen.findByText('일별 데이터 표'));const button=screen.getByRole('button',{name:'2026-01-01 근거 보기'});await user.click(button);expect(await screen.findByRole('dialog')).toHaveTextContent('문서 복원');expect(screen.getByRole('dialog')).toHaveTextContent('진행 중 1');await user.click(screen.getByRole('button',{name:'원문 근거 보기'}));expect(await screen.findByText('원문 업무 근거')).toBeInTheDocument();expect(f.api.read).toHaveBeenCalledWith('v',1,200);await user.keyboard('{Escape}');await waitFor(()=>expect(button).toHaveFocus());const handler=chart.on.mock.calls.find(call=>call[0]==='click')?.[1] as ((value:{dataIndex:number})=>void)|undefined;expect(handler).toBeTypeOf('function');act(()=>handler!({dataIndex:4}));expect(screen.getByRole('dialog')).toHaveTextContent('2026-01-01');});
 it('slow_query_preserves_canvas_and_only_manual_refresh_reads_again',async()=>{chart.init.mockReturnValue(chart);let finish!:(value:ProjectHistory)=>void;const f=knowledgeFixture({history:vi.fn().mockResolvedValueOnce({...history([point('2026-01-01','observed',0)]),basisId:'legacy'}).mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}))}),user=userEvent.setup();render(<HistoryFixture api={f.api} today="2026-01-03"/>);const canvas=await screen.findByRole('img',{name:'프로젝트 일별 진행현황 차트'});await waitFor(()=>expect(chart.setOption).toHaveBeenCalled());await user.click(screen.getByRole('button',{name:'기준별 차트 새로고침'}));expect(screen.getByRole('img',{name:'프로젝트 일별 진행현황 차트'})).toBe(canvas);await act(async()=>{finish({...history([point('2026-01-02','observed',0)]),basisId:'legacy'});});expect(f.api.history).toHaveBeenCalledTimes(2);expect(chart.init).toHaveBeenCalledTimes(1);});
 it('custom_range_preserves_missing_days_and_does_not_mix_legacy_basis',async()=>{chart.init.mockReturnValue(chart);const f=knowledgeFixture(),user=userEvent.setup();render(<HistoryFixture api={f.api} today="2026-04-30"/>);await user.selectOptions(await screen.findByLabelText('기준별 차트 기간'),'custom');await user.clear(screen.getByLabelText('과거 조회 시작일'));await user.type(screen.getByLabelText('과거 조회 시작일'),'2026-01-01');await user.click(screen.getByRole('button',{name:'기간 조회'}));await waitFor(()=>expect(f.api.history).toHaveBeenLastCalledWith('p','legacy','2026-01-01','2026-04-30'));await user.click(screen.getByText('일별 데이터 표'));expect(within(screen.getByRole('table')).getAllByRole('row')).toHaveLength(121);expect(within(screen.getByRole('table')).getAllByText('미수집')).toHaveLength(120);});
});

// 승인 반영이 자동 수집이나 문서 복원과 혼동되지 않는지 확인합니다.
it('labels the approved current state in both the table and the evidence dialog',async()=>{
 chart.init.mockReturnValue(chart);
 const approval={...point('2026-01-02','reconstructed',0),approvedCurrent:true};
 const f=knowledgeFixture({history:vi.fn(async()=>({...history([approval]),basisId:'legacy'}))});
 const user=userEvent.setup();
 render(<HistoryFixture api={f.api} today="2026-01-03"/>);
 await user.click(await screen.findByText('일별 데이터 표'));
 expect(within(screen.getByRole('table')).getByText('승인 반영')).toBeVisible();
 await user.click(screen.getByRole('button',{name:'2026-01-02 근거 보기'}));
 expect(await screen.findByRole('dialog')).toHaveTextContent('승인 반영');
});
it('opens the last 30 days for the default official progress basis',async()=>{
 chart.init.mockReturnValue(chart);
 const basis:NonNullable<ProjectProgressView['basis']>={basisId:'official',version:1,projectId:'p',kind:'development',name:'공식 체크리스트',tasks:[],authoritativeSourceIds:['s'],sourceVersionIds:['v']};
 const f=knowledgeFixture({history:vi.fn(async(_p,_b,from,through)=>({...history([point('2026-01-01','reconstructed')]),basisId:'official',from,through}))});
 render(<KnowledgeHistory api={f.api} project={project} progress={{...legacyProgress,mode:'managed',basis,bases:[basis]}} refreshVersion={0} onRefresh={()=>undefined} today="2026-01-20"/>);
 expect(screen.getByLabelText('차트 진행 기준')).toHaveValue('official');
 expect(screen.getByLabelText('기준별 차트 기간')).toHaveValue('30');
 await userEvent.setup().click(await screen.findByText('일별 데이터 표'));
 expect(screen.getByRole('button',{name:'2026-01-01 근거 보기'})).toBeVisible();
});
it('uses the current project basis and opens the exact representative and the same-day comparison',async()=>{
 const earlier={...point('2026-01-01','observed',1),segmentId:'s1'};
 const alternate=point('2026-01-02','correction',1);
 const representative={...point('2026-01-02','observed',2),counts:{total:9,verified:2,reportedComplete:5,inProgress:1,blocked:0},
  segmentId:'s2',boundary:'scopeChanged' as const,sourceSpans:[{versionId:'v2',sha256:'hash2',locator:{lines:{start:7,end:9}}}]};
 const f=knowledgeFixture({history:vi.fn(async(_p,basisId,from,through)=>({
  ...history([earlier,alternate,representative]),basisId,from,through,dailyPoints:[earlier,representative],comparisons:[earlier,alternate,representative],
 })),read:vi.fn(async versionId=>({versionId,sha256:'hash2',start:7,totalLines:9,text:versionId+' 원문'}))});
 chart.init.mockReturnValue(chart);
 const user=userEvent.setup();
 render(<KnowledgeHistory unified api={f.api} project={{...project,progressMode:'managed',progressBasisId:'official',progressBasisVersion:2}} refreshVersion={0} today="2026-01-03"/>);
 await user.click(await screen.findByText('일별 데이터 표'));
 expect(f.api.history).toHaveBeenCalledExactlyOnceWith('p','official','2025-12-05','2026-01-03');
 expect(screen.queryByLabelText('차트 진행 기준')).toBeNull();
 expect(screen.queryByLabelText('차트 기준 버전')).toBeNull();
 expect(screen.getByRole('button',{name:'2026-01-01 근거 보기'})).toBeVisible();
 await user.click(screen.getByRole('button',{name:'2026-01-02 근거 보기'}));
 const dialog=screen.getByRole('dialog');
 expect(dialog).toHaveTextContent('기준 v2');
 expect(dialog).toHaveTextContent('전체 9');
 await user.click(within(dialog).getByRole('button',{name:'원문 근거 보기'}));
 expect(await within(dialog).findByText('v2 원문')).toBeVisible();
 expect(f.api.read).toHaveBeenCalledWith('v2',7,200);
 await user.click(within(dialog).getByRole('button',{name:/기준 v1/}));
 expect(dialog).toHaveTextContent('전체 8');
 expect(within(dialog).queryByText('v2 원문')).toBeNull();
});
