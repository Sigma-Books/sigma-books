<!--
	Tableau des mouvements à justifier d'un dossier (L4, PR 17b-1 ; spec §9.6, A'8) : filtres (exercice,
	période, état, devise), synthèse par période, devise et état, lignes paginées par curseur. Lecture
	seule : rien ne s'écrit ici (les demandes groupées sont la PR 17b-2).

	Le libellé d'une ligne vient d'un fichier de relevé : donnée non fiable, réservée au cabinet,
	**toujours rendue comme du texte avec ses alertes** (F7.6), isolée (`dir="auto"`, `texte-externe`) ;
	aucune injection de HTML. Chaque montant est dans sa devise (aucune somme entre devises).
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import type { Exercice } from '#lib/api/referentiel.ts';
	import {
		ETATS_MOUVEMENT,
		lireTableau,
		type FiltresMouvements,
		type LigneMouvement,
		type Tableau
	} from '#lib/api/mouvements-justifier.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { afficherDate } from '#lib/dates.ts';
	import {
		libelleAlerteMouvement,
		libelleEtatMouvement,
		libellePeriode,
		lignesParDevise,
		montantDeLigne
	} from '#lib/mouvements-justifier.ts';
	import type { Regional } from '#lib/regional.ts';
	import MessageErreur from '../MessageErreur.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		exercices: Exercice[];
		filtres: FiltresMouvements;
		initiale: Tableau;
	}

	let { cabinet, dossier, regional, exercices, filtres, initiale }: Props = $props();

	// svelte-ignore state_referenced_locally
	let lignes = $state<LigneMouvement[]>(initiale.lignes);
	// svelte-ignore state_referenced_locally
	let suivant = $state<string | null>(initiale.suivant ?? null);
	let erreur = $state<ErreurApi | null>(null);
	/** Un seul chargement à la fois (double clic). */
	let enCours = $state(false);

	const pluriel = (n: number): string => (n > 1 ? 's' : '');
	const parDevise = $derived(lignesParDevise(initiale.synthese));

	async function chargerSuite(): Promise<void> {
		if (suivant === null || enCours) return;
		enCours = true;
		erreur = null;
		try {
			const page = await lireTableau(api, cabinet, dossier, filtres, suivant);
			const connues = new Set(lignes.map((l) => l.id));
			lignes = [...lignes, ...page.lignes.filter((l) => !connues.has(l.id))];
			suivant = page.suivant ?? null;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}
</script>

<form class="filtres" method="get" action={resolve('justification/')}>
	<input type="hidden" name="cabinet" value={cabinet} />
	<input type="hidden" name="dossier" value={dossier} />
	<div class="champ">
		<label for="filtre-exercice">Exercice</label>
		<select id="filtre-exercice" name="exercice">
			<option value="">Tous</option>
			{#each exercices as e (e.id)}
				<option value={e.id} selected={filtres.exercice === e.id}>{e.code}</option>
			{/each}
		</select>
	</div>
	<div class="champ">
		<label for="filtre-periode">Période</label>
		<select id="filtre-periode" name="periode">
			<option value="">Toutes</option>
			{#each exercices as e (e.id)}
				<optgroup label={`Exercice ${e.code}`}>
					{#each e.periodes as p (p.id)}
						<option value={p.id} selected={filtres.periode === p.id}>
							{afficherDate(p.debut, regional)} au {afficherDate(p.fin, regional)}
						</option>
					{/each}
				</optgroup>
			{/each}
		</select>
	</div>
	<div class="champ">
		<label for="filtre-etat">État de la demande</label>
		<select id="filtre-etat" name="etat">
			<option value="">Tous</option>
			{#each ETATS_MOUVEMENT as etat (etat)}
				<option value={etat} selected={filtres.etat === etat}>{libelleEtatMouvement(etat)}</option>
			{/each}
		</select>
	</div>
	<div class="champ">
		<label for="filtre-devise">Devise (trois lettres)</label>
		<input
			id="filtre-devise"
			name="devise"
			type="text"
			maxlength="3"
			pattern="[A-Za-z]{'{3}'}"
			autocomplete="off"
			value={filtres.devise ?? ''}
		/>
	</div>
	<div class="champ">
		<button type="submit" class="bouton">Filtrer</button>
		<a
			class="bouton bouton-secondaire"
			href={resolve(`justification/?cabinet=${cabinet}&dossier=${dossier}`)}
		>
			Effacer les filtres
		</a>
	</div>
</form>

<h2>Synthèse</h2>
{#if initiale.synthese.length === 0}
	<p>Aucun mouvement à justifier ne répond à ces filtres.</p>
{:else}
	<p class="detail" role="status">
		{initiale.total} ligne{pluriel(initiale.total)} :
		{#each parDevise as d, i (d.devise ?? 'inconnue')}
			{i > 0 ? ' ; ' : ''}{d.lignes} en {d.devise ?? 'devise illisible'}
		{/each}
		(jamais de somme entre devises).
	</p>
	{#if !initiale.synthese_complete}
		<p class="message message-avertissement" role="alert">
			La synthèse est tronquée (trop de groupes) : affinez les filtres pour la lire en entier.
		</p>
	{/if}
	<div class="defilement">
		<table>
			<caption class="visuellement-cache">Synthèse par période, devise et état</caption>
			<thead>
				<tr>
					<th scope="col">Période</th>
					<th scope="col">Devise</th>
					<th scope="col">État</th>
					<th scope="col" class="num">Lignes</th>
					<th scope="col" class="num">Entrées</th>
					<th scope="col" class="num">Sorties</th>
					<th scope="col" class="num">Demandes</th>
					<th scope="col" class="num">Réponses</th>
					<th scope="col" class="num">Pièces</th>
				</tr>
			</thead>
			<tbody>
				{#each initiale.synthese as g, i (i)}
					<tr>
						<td>{libellePeriode(g.periode, regional)}</td>
						<td>{g.devise ?? 'illisible'}</td>
						<td>{libelleEtatMouvement(g.etat)}</td>
						<td class="num">{g.lignes}</td>
						<td class="num">{montantDeLigne(g.entrees, g.devise, regional)}</td>
						<td class="num">{montantDeLigne(g.sorties, g.devise, regional)}</td>
						<td class="num">{g.demandes}</td>
						<td class="num">{g.reponses}</td>
						<td class="num">{g.pieces}</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}

<h2>Mouvements</h2>
{#if lignes.length === 0}
	<p>Aucun mouvement à justifier.</p>
{:else}
	<p class="detail" role="status">
		{lignes.length} affichée{pluriel(lignes.length)} sur {initiale.total}.
	</p>
	<div class="defilement">
		<table>
			<caption class="visuellement-cache">Mouvements à justifier</caption>
			<thead>
				<tr>
					<th scope="col">Date</th>
					<th scope="col">Libellé du relevé</th>
					<th scope="col" class="num">Reste à justifier</th>
					<th scope="col">Compte de trésorerie</th>
					<th scope="col">État</th>
				</tr>
			</thead>
			<tbody>
				{#each lignes as l (l.id)}
					<tr>
						<td>{afficherDate(l.date, regional)}</td>
						<td>
							<span class="texte-externe" dir="auto">{l.libelle}</span>
							{#if l.alertes.length > 0}
								<ul class="alertes" aria-label="Alertes sur ce libellé">
									{#each l.alertes as a, i (i)}
										<li class="message message-avertissement">{libelleAlerteMouvement(a.code)}</li>
									{/each}
								</ul>
							{/if}
						</td>
						<td class="num">
							{montantDeLigne(l.montant, l.devise, regional)}
							{#if l.montant_releve !== l.montant}
								<br />
								<span class="detail">
									sur {montantDeLigne(l.montant_releve, l.devise, regional)} au relevé
								</span>
							{/if}
						</td>
						<td>
							{#if l.compte_tresorerie !== null}
								<span class="texte-externe" dir="auto">{l.compte_tresorerie.nom}</span>
								<span class="detail">
									({l.compte_tresorerie.compte}, journal
									<span class="texte-externe" dir="auto">{l.compte_tresorerie.journal}</span>)
								</span>
							{:else}
								—
							{/if}
						</td>
						<td>{libelleEtatMouvement(l.etat)}</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}
{#if erreur}
	<MessageErreur {erreur} contexte="La suite n’a pas pu être chargée." />
{/if}
{#if suivant !== null}
	<p>
		<button
			type="button"
			class="bouton bouton-secondaire"
			disabled={enCours}
			onclick={chargerSuite}
		>
			Charger la suite
		</button>
	</p>
{/if}

<style>
	.filtres {
		display: flex;
		flex-wrap: wrap;
		gap: var(--espace-3);
		align-items: flex-end;
		margin-bottom: var(--espace-4);
	}

	.num {
		text-align: right;
		font-variant-numeric: tabular-nums;
	}

	.texte-externe {
		unicode-bidi: isolate;
		overflow-wrap: anywhere;
	}

	.alertes {
		list-style: none;
		margin: var(--espace-1) 0 0;
		padding: 0;
	}
</style>
