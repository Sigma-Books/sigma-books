<!--
	État de rapprochement à une date : soldes, écart et listes de suspens, avertissements du serveur ;
	figement (pièce interne, ajout seul, « relevé importé, non certifié »).

	Un écart nul ne suffit pas à lire l'état : l'écart égale l'ouverture comptable moins l'ouverture du relevé,
	chaque pointage étant équilibré ; les ÉLÉMENTS NON POINTÉS des deux côtés sont listés avec leur partie non
	pointée (les « chevauchements de dates » de la fiche 52 de l'AUDCIF). `ouvertures_discordantes` et
	`a_nouveaux_presents` sont des avertissements, jamais des refus.

	Figement : réservé à l'administrateur et au valideur ; l'interface masque le bouton, le serveur décide.
	Aucun moteur n'a d'état figé (ADR 0034 point 9, B3 : choix Sigma) ; Odoo présente un relevé « complet »
	par un indicateur calculé (`account/models/account_bank_statement.py:190-194`, `_compute_is_complete`),
	Sigma fige un instantané.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		figerEtat,
		lireEtat,
		type EtatFigement,
		type EtatRapprochement
	} from '#lib/api/rapprochement.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import TexteReleve from '#lib/composants/releves/TexteReleve.svelte';
	import { afficherDate, dateDuJour } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { dateHeure } from '#lib/instants.ts';
	import {
		libelleQualiteReleve,
		libelleSourceOuverture,
		messageAvertissementRapprochement
	} from '#lib/rapprochement.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		compte: Uuid;
		regional: Regional;
		/** Masquage seulement : le serveur refuse hors administrateur et valideur. */
		peutFiger: boolean;
		onmaj: () => void;
	}

	let { cabinet, dossier, compte, regional, peutFiger, onmaj }: Props = $props();

	// svelte-ignore state_referenced_locally
	let date = $state(dateDuJour(regional.fuseau));
	let etat = $state<EtatRapprochement | null>(null);
	let fige = $state<EtatFigement | null>(null);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let zone = $state<HTMLElement>();

	async function calculer(e?: SubmitEvent): Promise<void> {
		e?.preventDefault();
		erreur = null;
		fige = null;
		if (enCours || date === '') return;
		enCours = true;
		try {
			etat = await lireEtat(api, cabinet, dossier, compte, date);
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
			etat = null;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	async function figer(): Promise<void> {
		erreur = null;
		if (enCours || etat === null) return;
		enCours = true;
		try {
			fige = await figerEtat(api, cabinet, dossier, compte, etat.date);
			etat = fige;
			onmaj();
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	const montant = (m: string) => `${afficherMontant(m, regional)}`;
</script>

<section aria-labelledby="titre-etat">
	<h2 id="titre-etat">État de rapprochement</h2>
	<p class="aide">
		Calculé par le serveur à la date choisie, avec les pointages non rompus dont toutes les lignes
		sont datées au plus tard ce jour-là. Figer l’état en garde un instantané non modifiable ; il ne
		verrouille aucun pointage.
	</p>
	<form onsubmit={calculer} class="barre-actions">
		<div class="champ">
			<label for="etat-date">Date de l’état</label>
			<input id="etat-date" type="date" bind:value={date} />
		</div>
		<button type="submit" class="bouton" disabled={enCours || date === ''}>Calculer l’état</button>
	</form>

	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}<MessageMetier {erreur} contexte="L’état n’a pas pu être établi." />{/if}
		{#if fige}
			<div class="message message-succes" role="status">
				<p>
					État figé le {dateHeure(fige.calcule_le, regional)} comme pièce interne (empreinte
					<span class="mono">{fige.empreinte.slice(0, 16)}…</span>). {libelleQualiteReleve(
						fige.qualite_releve
					)}.
				</p>
			</div>
		{/if}
	</div>

	{#if etat}
		{#each etat.avertissements as a (a)}
			<div class="message message-avertissement" role="status">
				<p>{messageAvertissementRapprochement(a)}</p>
			</div>
		{/each}
		<div
			class={`message ${etat.ecart_nul ? 'message-succes' : 'message-avertissement'}`}
			role="status"
		>
			<p>
				Au {afficherDate(etat.date, regional)} : écart {montant(etat.ecart)}
				{regional.devise}
				{etat.ecart_nul
					? '(nul : les ouvertures concordent et chaque différence de soldes est un suspens listé ci-dessous).'
					: '(non nul : les ouvertures ne concordent pas).'}
			</p>
		</div>
		<div class="defilement" role="region" aria-label="Soldes de l’état de rapprochement">
			<table class="table-edition">
				<caption>Soldes ({regional.devise}) : {libelleQualiteReleve(etat.qualite_releve)}</caption>
				<thead>
					<tr>
						<th scope="col"><span class="sr-only">Élément</span></th>
						<th scope="col" class="num">Relevé</th>
						<th scope="col" class="num">Comptabilité</th>
					</tr>
				</thead>
				<tbody>
					<tr>
						<th scope="row">
							Ouverture ({libelleSourceOuverture(etat.ouverture.releve_source)}{etat.depart === null
								? ''
								: `, départ ${afficherDate(etat.depart, regional)}`})
						</th>
						<td class="num">{montant(etat.ouverture.releve)}</td>
						<td class="num">{montant(etat.ouverture.comptable)}</td>
					</tr>
					<tr>
						<th scope="row">Éléments non pointés</th>
						<td class="num">{montant(etat.non_pointe_releve)}</td>
						<td class="num">{montant(etat.non_pointe_comptable)}</td>
					</tr>
					<tr class="total">
						<th scope="row">Solde à la date</th>
						<td class="num">{montant(etat.solde_releve)}</td>
						<td class="num">{montant(etat.solde_comptable)}</td>
					</tr>
				</tbody>
			</table>
		</div>

		<h3>Suspens côté relevé</h3>
		{#if etat.suspens_releve.length === 0}
			<p>Aucune ligne de relevé non pointée à cette date.</p>
		{:else}
			<div class="defilement" role="region" aria-label="Suspens côté relevé">
				<table class="table-edition">
					<caption>Lignes de relevé non pointées ({regional.devise})</caption>
					<thead>
						<tr>
							<th scope="col">Date</th>
							<th scope="col">Libellé</th>
							<th scope="col" class="num">Montant</th>
							<th scope="col" class="num">Non pointé</th>
						</tr>
					</thead>
					<tbody>
						{#each etat.suspens_releve as s (s.ligne)}
							<tr>
								<td>{afficherDate(s.date, regional)}</td>
								<td><TexteReleve texte={s.libelle} alertes={s.alertes} champ="libelle" /></td>
								<td class="num">{montant(s.montant)}</td>
								<td class="num">{montant(s.non_pointe)}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}

		<h3>Suspens côté comptabilité</h3>
		{#if etat.suspens_comptable.length === 0}
			<p>Aucune ligne d’écriture non pointée à cette date.</p>
		{:else}
			<div class="defilement" role="region" aria-label="Suspens côté comptabilité">
				<table class="table-edition">
					<caption>Lignes d’écriture non pointées ({regional.devise})</caption>
					<thead>
						<tr>
							<th scope="col">Date</th>
							<th scope="col">Écriture</th>
							<th scope="col">N°</th>
							<th scope="col" class="num">Montant</th>
							<th scope="col" class="num">Non pointé</th>
						</tr>
					</thead>
					<tbody>
						{#each etat.suspens_comptable as s (`${s.ecriture}:${s.position}`)}
							<tr>
								<td>{afficherDate(s.date, regional)}</td>
								<td class="mono">{s.numero}</td>
								<td>{s.position}</td>
								<td class="num">{montant(s.montant)}</td>
								<td class="num">{montant(s.non_pointe)}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}

		{#if peutFiger && fige === null}
			<p class="aide">
				Figer écrit l’état comme pièce interne, en ajout seul ; un nouveau figement pour la même
				date s’ajoute, l’ancien reste. L’état figé atteste ce qui a été calculé à cet instant.
			</p>
			<button type="button" class="bouton" disabled={enCours} onclick={figer}>
				Figer l’état au {afficherDate(etat.date, regional)}
			</button>
		{/if}
	{/if}
</section>
