// 상단 수동 갱신의 진행 표시, 결과와 재실행을 검증한다.
import {act,fireEvent,render,screen,within} from '@testing-library/react';
import {expect,it,vi} from 'vitest';
import App from '../../src/App';
import type {KnowledgeApi} from '../../src/knowledge/api';
import {dashboardFixture,knowledgeFixture} from './knowledge-fixture';

vi.mock('echarts/core',()=>({
 use:()=>{},
 init:()=>({setOption:()=>{},resize:()=>{},dispose:()=>{},on:()=>{}}),
}));

function deferred<T>(){
 let resolve!:(value:T)=>void;
 const promise=new Promise<T>(done=>{resolve=done;});
 return {promise,resolve};
}

it('shows progress until project sources finish and starts a new check after completion',async()=>{
 const api=dashboardFixture();
 const scan=deferred<{sources:unknown[]}>();
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='refresh_project_sources')return await scan.promise as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const project=await screen.findByRole('button',{name:'샘플 프로젝트 상세 열기'});
 const button=screen.getByRole('button',{name:'지금 확인'});
 fireEvent.click(button);
 expect(screen.getByText(/갱신 중 ·/)).toBeVisible();
 expect(button).toBeDisabled();
 fireEvent.click(button);
 expect(api.refresh).toHaveBeenCalledTimes(1);
 expect(project).toBeVisible();
 await act(async()=>{scan.resolve({sources:[]});});
 expect(await screen.findByText(/확인 완료/)).toBeVisible();
 expect(button).toBeEnabled();
 fireEvent.click(button);
 expect(api.refresh).toHaveBeenCalledTimes(2);
 await screen.findByText(/확인 완료/);
});

it('refreshes a healthy project while keeping the last good counts for a failed project',async()=>{
 const api=dashboardFixture();
 const first=await api.snapshot();
 const p=first.projects[0];
 first.projects=[
  {...p,total:3,reportedComplete:1},
  {...p,id:'other',name:'두 번째 프로젝트',total:5,reportedComplete:2},
 ];
 const later={...first,projects:[
  {...first.projects[0],reportedComplete:2},
  {...first.projects[1],total:0,reportedComplete:0,sourceErrors:['상태 파일을 읽지 못했습니다.']},
 ]};
 vi.mocked(api.snapshot).mockResolvedValueOnce(first).mockResolvedValue(later);
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='refresh_project_sources')return {sources:[{sourceId:'nas',projectIds:['other'],state:'timeout',reason:'NAS 시간 초과'}]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const updated=await screen.findByRole('button',{name:'샘플 프로젝트 상세 열기'});
 const retained=screen.getByRole('button',{name:'두 번째 프로젝트 상세 열기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 const summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByRole('status')).toHaveTextContent('일부 확인 필요');
 expect(within(summary).getByText('수치 갱신')).toBeVisible();
 expect(within(summary).getByText('읽기 실패')).toBeVisible();
 expect(within(summary).getByText(/NAS 시간 초과/)).toBeVisible();
 expect(within(updated).getByText('완료 보고 2')).toBeVisible();
 expect(within(retained).getByText('전체 5개')).toBeVisible();
});

it('reports a source check delay instead of completing a refresh when all projects are waiting',async()=>{
 const api=dashboardFixture();
 const first=await api.snapshot();
 const p=first.projects[0];
 first.projects=[p,{...p,id:'other',name:'두 번째 프로젝트'}];
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='refresh_project_sources')return {sources:[{sourceId:'local',projectIds:[p.id,'other'],state:'delayed',reason:'다른 문서 확인이 진행 중입니다.'}]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 상세 열기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 const summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByRole('status')).toHaveTextContent('원본 확인 지연 · 2개 프로젝트');
 expect(within(summary).getByRole('status')).not.toHaveTextContent('확인 완료');
});
