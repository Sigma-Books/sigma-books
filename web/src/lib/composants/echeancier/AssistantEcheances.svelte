<!--
	Assistant d'échéances à la saisie : le serveur calcule les termes d'une condition pour une date et
	un montant ; l'écran affiche. Rien n'est écrit. La date de référence est la date comptable de
	l'écriture (ADR 0033, point 3).
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { calculerEcheances, type CalculEcheances, type Condition } from '#lib/api/echeancier.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate, dateDuJour, estDateIso } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { decrireCondition } from '#lib/echeancier.ts';
	import { diagnostiquerMontant } from '#lib/montants.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		conditions: readonly Condition[];
	}

	let { cabinet, dossier, regional, conditions }: Props = $props();

	let condition = $state('');
	// svelte-ignore state_referenced_locally
	let date = $state(dateDuJour(regional.fuseau));
	let montant = $state('');
	let calcul = $state<CalculEcheances | null>(null);
	let erreur = $state<ErreurApi | null>(null);
	let probleme = $state<string | null>(null);
	let enCours = $state(false);

	const actives = $derived(conditions.filter((c) => c.actif));
	const choisie = $derived(conditions.find((c) => c.id === condition) ?? null);

	async function calculer(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		erreur = null;
		calcul = null;
		probleme = null;
		const lu = diagnostiquerMontant(montant, regional);
		if (condition === '') probleme = 'Choisissez une condition de règlement.';
		else if (!estDateIso(date)) probleme = 'La date est obligatoire.';
		else if (!lu.ok) {
			probleme =
				lu.motif === 'trop_de_decimales'
					? `Le montant a plus de décimales que la devise de tenue (${regional.decimales}).`
					: 'Le montant est illisible (séparateur décimal du dossier).';
		}
		if (probleme !== null || !lu.ok) return;
		enCours = true;
		try {
			calcul = await calculerEcheances(api, cabinet, dossier, condition, date, lu.montant);
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}
</script>

<p class="aide">
	Aide à la saisie : le serveur répartit le montant selon les termes de la condition. Rien n’est
	enregistré.
</p>

{#if actives.length === 0}
	<p>Aucune condition de règlement active dans ce dossier.</p>
{:else}
	<form onsubmit={calculer} novalidate>
		<div class="grille-filtre">
			<div class="champ">
				<label for="assistant-condition">Condition de règlement</label>
				<select
					id="assistant-condition"
					bind:value={condition}
					aria-invalid={probleme !== null && condition === ''}
				>
					<option value="">— Choisir —</option>
					{#each actives as c (c.id)}
						<option value={c.id}>{c.code} — {c.libelle}</option>
					{/each}
				</select>
			</div>
			<div class="champ">
				<label for="assistant-date">Date comptable de l’écriture</label>
				<input id="assistant-date" type="date" required bind:value={date} />
			</div>
			<div class="champ">
				<label for="assistant-montant">Montant total ({regional.devise})</label>
				<input
					id="assistant-montant"
					type="text"
					inputmode="decimal"
					autocomplete="off"
					bind:value={montant}
					aria-describedby="assistant-probleme"
				/>
			</div>
		</div>
		{#if choisie}
			<p class="aide">Termes : {decrireCondition(choisie, regional).join(' ; ')}.</p>
		{/if}
		<span id="assistant-probleme" class="erreur-champ" role="alert">{probleme ?? ''}</span>
		<div class="barre-actions">
			<button type="submit" class="bouton" disabled={enCours}>Calculer les échéances</button>
		</div>
	</form>
{/if}

{#if erreur}
	<MessageMetier {erreur} contexte="Les échéances n’ont pas pu être calculées." />
{/if}

{#if calcul}
	<div class="defilement" role="region" aria-label="Échéances calculées">
		<table class="table-edition">
			<caption>
				Échéances calculées pour {afficherMontant(calcul.montant, regional)}
				{regional.devise} au {afficherDate(calcul.date, regional)}
			</caption>
			<thead>
				<tr>
					<th scope="col">Terme</th>
					<th scope="col">Échéance</th>
					<th scope="col" class="num">Montant</th>
				</tr>
			</thead>
			<tbody>
				{#each calcul.termes as t, i (i)}
					<tr>
						<td>{i + 1}</td>
						<td>{afficherDate(t.date, regional)}</td>
						<td class="num">{afficherMontant(t.montant, regional)}</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}

<style>
	.erreur-champ {
		display: block;
		min-height: 1.2em;
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}
</style>
