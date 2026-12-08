// 프로젝트 문서·진행 기준·미분류 검토와 안전한 원문 표시를 검증한다.
import {render,screen,waitFor} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {describe,it,expect,vi} from 'vitest';
import ProjectKnowledge from '../../src/knowledge/ProjectKnowledge';
import type {ProjectProgress} from '../../src/contracts';
import type {ProjectProgressView,ProgressBasis,DocumentVersion} from '../../src/knowledge/contracts';
import type {KnowledgeApi} from '../../src/knowledge/api';
import {knowledgeFixture} from './knowledge-fixture';
vi.mock('echarts/core',()=>({
 use:vi.fn(),
 init:()=>({on:vi.fn(),setOption:vi.fn(),resize:vi.fn(),dispose:vi.fn()}),
}));
const project:ProjectProgress={id:'p',name:'프로젝트',root:'C:/work/p',total:0,verified:0,reportedComplete:0,inProgress:0,blocked:0,updatedAt:null,currentTask:'',tasks:[]};
function basis(id:string,name:string,kind:ProgressBasis['kind'],n:number,r:number):ProgressBasis{return {basisId:id,version:1,projectId:'p',name,kind,authoritativeSourceIds:[],sourceVersionIds:[],tasks:Array.from({length:n},(_,i)=>({taskId:`T${i}`,title:`작업 ${i}`,revision:1,state:i<r?'reportedComplete':'pending'}))};}
const doc:DocumentVersion={versionId:'v',documentId:'d',sourceId:'s',path:'HANDOVER_sample.md',sha256:'same',bytes:100,capturedAt:'2026-01-01T00:00:00Z',kind:'handover'};
describe('프로젝트 문서 관리',()=>{
 it('opens other bases and their versions from the project work history',async()=>{
  const dev=basis('dev','개발 Task','development',8,6);
  const uat={...basis('uat','최종 검증','acceptance',2,0),version:2,versions:[1,2]};
  const f=knowledgeFixture({progress:vi.fn<KnowledgeApi['progress']>(async()=>({
   projectId:'p',revision:2,mode:'managed',basis:dev,bases:[dev,uat],
   counts:{total:8,verified:0,reportedComplete:6,inProgress:0,blocked:0},reportRatio:0.75,verifiedRatio:0,sourceFreshness:'fresh',
  })),history:vi.fn<KnowledgeApi['history']>(async(projectId,basisId,from,through)=>({
   projectId,basisId,from,through,points:[{
    date:through,basisVersion:1,counts:{total:2,verified:0,reportedComplete:0,blocked:0},origin:'observed',coverage:'complete',capturedAt:through+'T10:00:00Z',sourceSpans:[],
   }],workEntries:[],
  }))});
  const user=userEvent.setup();
  render(<ProjectKnowledge api={f.api} project={{...project,progressMode:'managed'}} refreshVersion={0}/>);
  await user.click(screen.getByRole('tab',{name:'작업 이력'}));
  expect(screen.queryByLabelText('차트 진행 기준')).toBeNull();
  await user.click(await screen.findByText('기준별 진행 차트'));
  await user.selectOptions(await screen.findByLabelText('차트 진행 기준'),'uat');
  await waitFor(()=>expect(f.api.history).toHaveBeenLastCalledWith('p','uat',expect.any(String),expect.any(String)));
  await user.selectOptions(await screen.findByLabelText('차트 기준 버전'),'1');
  expect(screen.getByLabelText('차트 기준 버전')).toHaveValue('1');
 });
 it('keeps_loaded_document_pages_during_background_updates',async()=>{const first=Array.from({length:100},(_,i)=>({...doc,versionId:'v'+i,documentId:'d'+i,path:'note'+i+'.md',sha256:'h'+i}));const f=knowledgeFixture({documents:vi.fn(async(_id,page=0)=>({documents:page===0?first:[{...doc,versionId:'last',path:'last.md',sha256:'last'}],page,pageSize:100}))}),user=userEvent.setup();const {rerender}=render(<ProjectKnowledge api={f.api} project={project} refreshVersion={0}/>);await user.click(screen.getByRole('tab',{name:'핸드오버·문서'}));await user.click(await screen.findByRole('button',{name:'문서 더 보기'}));await screen.findByRole('checkbox',{name:'last.md 분석에 포함'});rerender(<ProjectKnowledge api={f.api} project={project} refreshVersion={1}/>);await waitFor(()=>expect(f.api.progress).toHaveBeenCalledTimes(2));expect(screen.queryByRole('checkbox',{name:'last.md 분석에 포함'})).not.toBeNull();});
 it('basis_conflict_keeps_editor_and_error_during_background_refresh',async()=>{const dev=basis('dev','개발 Task','development',1,0);const view:ProjectProgressView={projectId:'p',revision:0,mode:'legacy',basis:dev,bases:[dev],counts:{total:1,verified:0,reportedComplete:0,inProgress:0,blocked:0},reportRatio:0,verifiedRatio:0,sourceFreshness:'unlinked'};const f=knowledgeFixture({progress:vi.fn(async()=>view)}),user=userEvent.setup();vi.spyOn(f.api,'execute').mockRejectedValue(new Error('project_progress_revision_conflict'));const {rerender}=render(<ProjectKnowledge api={f.api} project={project} refreshVersion={0}/>);await user.click(screen.getByRole('tab',{name:'체크리스트'}));await user.click(await screen.findByRole('button',{name:'기준 항목 편집'}));await user.clear(screen.getByLabelText('기준 이름'));await user.type(screen.getByLabelText('기준 이름'),'작성 중인 기준');await user.click(screen.getByRole('button',{name:'진행 기준 저장'}));expect(await screen.findByRole('alert')).toHaveTextContent('conflict');rerender(<ProjectKnowledge api={f.api} project={project} refreshVersion={1}/>);await waitFor(()=>expect(f.api.progress).toHaveBeenCalledTimes(2));expect(screen.getByRole('alert')).toHaveTextContent('conflict');expect(screen.getByLabelText('기준 이름')).toHaveValue('작성 중인 기준');});
 it('project_shows_development_and_acceptance',async()=>{const dev=basis('dev','개발 Task','development',87,28),uat=basis('uat','최종 검증','acceptance',22,0);const view:ProjectProgressView={projectId:'p',revision:0,mode:'legacy',basis:dev,bases:[dev,uat],counts:{total:87,verified:0,reportedComplete:28,inProgress:0,blocked:0},reportRatio:28/87,verifiedRatio:0,sourceFreshness:'unlinked'};const f=knowledgeFixture({progress:vi.fn(async()=>view)}),user=userEvent.setup();render(<ProjectKnowledge api={f.api} project={project} refreshVersion={0}><p>기존 개요</p></ProjectKnowledge>);await user.click(screen.getByRole('tab',{name:'체크리스트'}));expect(await screen.findByText('28 / 87')).toBeInTheDocument();expect(screen.getByText('0 / 22')).toBeInTheDocument();});
 it('document_aliases_do_not_duplicate_work',async()=>{const f=knowledgeFixture({documents:vi.fn(async()=>({documents:[doc,{...doc,versionId:'v2',documentId:'d2',path:'archive-copy.md'}],page:0,pageSize:100}))}),user=userEvent.setup();render(<ProjectKnowledge api={f.api} project={project} refreshVersion={0}/>);await user.click(screen.getByRole('tab',{name:'핸드오버·문서'}));await user.click(await screen.findByRole('checkbox',{name:'HANDOVER_sample.md 분석에 포함'}));await user.click(screen.getByRole('button',{name:'Codex 분석 요청'}));await waitFor(()=>expect(f.api.createAnalysis).toHaveBeenCalledWith('p',['v'],undefined,undefined));expect(screen.getByText('동일 내용 2개 위치')).toBeInTheDocument();});
 it('ambiguous_link_needs_review',async()=>{const f=knowledgeFixture(),user=userEvent.setup();const execute=vi.fn(async(_command:string,_args?:Record<string,unknown>)=>({documents:[doc],page:0,pageSize:100}));f.api.execute=async<T,>(command:string,args?:Record<string,unknown>)=>await execute(command,args) as T;render(<ProjectKnowledge api={f.api} project={project} refreshVersion={0}/>);await user.click(screen.getByRole('tab',{name:'핸드오버·문서'}));await user.click(await screen.findByRole('button',{name:'미분류 문서 확인'}));expect(await screen.findByText('HANDOVER_sample.md')).toBeInTheDocument();expect(execute).not.toHaveBeenCalledWith('set_document_project_link',expect.anything());await user.click(screen.getByRole('button',{name:'이 프로젝트에 연결'}));await waitFor(()=>expect(execute).toHaveBeenCalledWith('set_document_project_link',expect.objectContaining({projectId:'p',documentId:'d',expectedProjectRevision:0})));});
 it('unsafe_document_is_plain_text_and_modal_restores_focus',async()=>{const text='<img src=x onerror=alert(1)>\ngit push --force';const f=knowledgeFixture({documents:vi.fn(async()=>({documents:[doc],page:0,pageSize:100})),read:vi.fn(async()=>({versionId:'v',sha256:'same',start:1,totalLines:2,text}))}),user=userEvent.setup();const {container}=render(<ProjectKnowledge api={f.api} project={project} refreshVersion={0}/>);await user.click(screen.getByRole('tab',{name:'핸드오버·문서'}));const opener=await screen.findByRole('button',{name:'HANDOVER_sample.md 원문 보기'});await user.click(opener);const dialog=await screen.findByRole('dialog');expect(dialog.textContent).toContain(text);expect(container.querySelector('img')).toBeNull();await user.keyboard('{Escape}');await waitFor(()=>expect(opener).toHaveFocus());});
});
