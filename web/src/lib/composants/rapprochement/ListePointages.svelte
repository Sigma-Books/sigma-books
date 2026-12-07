<!--
	Pointages du compte (les plus récents d'abord, rompus compris) et leur rupture. Ajout seul : une
	rupture ne supprime rien, elle rend aux lignes leur part ; elle n'est JAMAIS refusée parce que
	l'état de rapprochement est figé : le serveur l'enregistre avec l'avertissement `pointage_fige`
	(ADR 0034 point 9, B3 : aucun moteur ne verrouille un rapprochement ; choix Sigma).

	Le bouton « Pointer les propositions validées » appelle la route explicite du serveur : les lignes de
	relevé dont le brouillon proposé est devenu une écriture validée sont pointées avec elle.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		listerPointages,
		MOTIF_RUPTURE_OCTETS_MAX,
		pointerPropositions,
		rompre,
		type Pointage,
		type PropositionsPointees,
		type RuptureCreee
	} from '#lib/api/rapprochement.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import {
		libelleOrigine,
		messageAvertissementRapprochement,
		messageIgnoree
	} from '#lib/rapprochement.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		compte: Uuid;
		pointages: readonly Pointage[];
		suivant: number | null;
		regional: Regional;
		peutPointer: boolean;
		onmaj: () => void;
	}

	let { cabinet, dossier, compte, pointages, suivant, regional, peutPointer, onmaj }: Props =
		$props();

	// svelte-ignore state_referenced_locally
	let lus = $state<Pointage[]>([...pointages]);
	// svelte-ignore state_referenced_locally
	let curseur = $state<number | null>(suivant);
	// La page relit la liste après une mutation (pointage fait dans l'autre section, rupture, propositions) :
	// l'état copié suit les nouvelles données, le nouveau pointage apparaît.
	$effect(() => {
		lus = [...pointages];
		curseur = suivant;
	});

	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let rupture = $state<RuptureCreee | null>(null);
	let proposees = $state<PropositionsPointees | null>(null);
	let rompreId = $state<string | null>(null);
	let motif = $state('');
	let tente = $state(false);
	let zone = $state<HTMLElement>();

	const octets = $derived(new TextEncoder().encode(motif.trim()).length);
	const motifInvalide = $derived(octets === 0 || octets > MOTIF_RUPTURE_OCTETS_MAX);

	async function relire(): Promise<void> {
		const p = await listerPointages(api, cabinet, dossier, compte);
		lus = p.pointages;
		curseur = p.suivant;
	}

	async function suite(): Promise<void> {
		if (curseur === null || enCours) return;
		enCours = true;
		try {
			const p = await listerPointages(api, cabinet, dossier, compte, curseur);
			const vus = new Set(lus.map((x) => x.id));
			lus = [...lus, ...p.pointages.filter((x) => !vus.has(x.id))];
			curseur = p.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	async function agir(travail: () => Promise<void>): Promise<void> {
		erreur = null;
		rupture = null;
		proposees = null;
		if (enCours) return;
		enCours = true;
		try {
			await travail();
			await relire();
			onmaj();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
			if (e.statut === 409) await relire().catch(() => {});
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	async function surRompre(id: string): Promise<void> {
		tente = true;
		if (motifInvalide) return;
		await agir(async () => {
			rupture = await rompre(api, cabinet, dossier, id, motif);
			rompreId = null;
			motif = '';
			tente = false;
		});
	}

	const surPropositions = () =>
		agir(async () => {
			proposees = await pointerPropositions(api, cabinet, dossier, compte);
		});

	const montantTotal = (p: Pointage) =>
		`${afficherMontant(p.montant, regional)} ${regional.devise}`;
</script>

<section aria-labelledby="titre-pointages">
	<h2 id="titre-pointages">Pointages</h2>
	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}<MessageMetier {erreur} contexte="L’opération n’a pas été faite." />{/if}
		{#if rupture}
			<div class="message message-succes" role="status">
				<p>Pointage rompu : ses lignes retrouvent leur part (rupture n° {rupture.rang}).</p>
			</div>
			{#each rupture.avertissements as a (a)}
				<div class="message message-avertissement" role="status">
					<p>{messageAvertissementRapprochement(a)}</p>
				</div>
			{/each}
		{/if}
		{#if proposees}
			<div class="message message-succes" role="status">
				<p>
					{proposees.pointages.length} proposition(s) validée(s) pointée(s).
					{proposees.ignorees.length > 0
						? `${proposees.ignorees.length} ligne(s) ignorée(s) :`
						: ''}
				</p>
				<ul>
					{#each proposees.ignorees as i (i.ligne_releve)}
						<li>{messageIgnoree(i.code)}</li>
					{/each}
				</ul>
			</div>
		{/if}
	</div>

	{#if peutPointer}
		<p class="aide">
			Une ligne de relevé dont le brouillon proposé est devenu une écriture validée se pointe avec
			elle, pour leurs résiduels s’ils sont égaux.
		</p>
		<button
			type="button"
			class="bouton bouton-secondaire"
			disabled={enCours}
			onclick={surPropositions}
		>
			Pointer les propositions validées
		</button>
	{/if}

	{#if lus.length === 0}
		<p>Aucun pointage pour ce compte.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Pointages du compte">
			<table class="table-edition">
				<caption>Pointages ({regional.devise})</caption>
				<thead>
					<tr>
						<th scope="col">N°</th>
						<th scope="col">Date</th>
						<th scope="col">Origine</th>
						<th scope="col" class="num">Montant</th>
						<th scope="col" class="num">Lignes de relevé</th>
						<th scope="col" class="num">Lignes d’écriture</th>
						<th scope="col">État</th>
						{#if peutPointer}<th scope="col"><span class="sr-only">Actions</span></th>{/if}
					</tr>
				</thead>
				<tbody>
					{#each lus as p (p.id)}
						<tr>
							<th scope="row">{p.rang}</th>
							<td>{afficherDate(p.date, regional)}</td>
							<td>{libelleOrigine(p.origine)}</td>
							<td class="num">{montantTotal(p)}</td>
							<td class="num">{p.releve.length}</td>
							<td class="num">{p.ecritures.length}</td>
							<td>
								{#if p.rupture !== null}
									Rompu le {afficherDate(p.rupture.date, regional)}
									(<bdi>{p.rupture.motif}</bdi>)
								{:else}
									Actif
								{/if}
							</td>
							{#if peutPointer}
								<td>
									{#if p.rupture === null}
										<button
											type="button"
											class="bouton bouton-secondaire"
											disabled={enCours}
											aria-label={`Rompre le pointage n° ${p.rang}`}
											onclick={() => {
												rompreId = rompreId === p.id ? null : p.id;
												motif = '';
												tente = false;
											}}
										>
											Rompre
										</button>
									{/if}
								</td>
							{/if}
						</tr>
						{#if rompreId === p.id}
							<tr>
								<td colspan={peutPointer ? 8 : 7}>
									<form
										onsubmit={(e) => {
											e.preventDefault();
											void surRompre(p.id);
										}}
									>
										<div class="champ">
											<label for={`motif-${p.id}`}>
												Motif de la rupture du pointage n° {p.rang}
											</label>
											<input
												id={`motif-${p.id}`}
												type="text"
												bind:value={motif}
												autocomplete="off"
												aria-invalid={tente && motifInvalide ? 'true' : undefined}
												aria-describedby={tente && motifInvalide
													? `motif-erreur-${p.id}`
													: undefined}
											/>
											<span class="aide">
												Ajout seul : la rupture ne supprime rien. Même si un état figé couvre ce
												pointage, elle est enregistrée, avec un avertissement.
											</span>
										</div>
										{#if tente && motifInvalide}
											<div id={`motif-erreur-${p.id}`} class="message message-erreur" role="alert">
												<p>Le motif est obligatoire ({MOTIF_RUPTURE_OCTETS_MAX} octets au plus).</p>
											</div>
										{/if}
										<button type="submit" class="bouton" disabled={enCours}>
											Confirmer la rupture
										</button>
									</form>
								</td>
							</tr>
						{/if}
					{/each}
				</tbody>
			</table>
		</div>
		{#if curseur !== null}
			<p>
				<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={suite}>
					Charger la suite des pointages
				</button>
			</p>
		{/if}
	{/if}
</section>
