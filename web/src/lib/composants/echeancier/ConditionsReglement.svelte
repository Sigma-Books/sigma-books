<!--
	Conditions de règlement du dossier : liste (dont les modèles d'usage créés avec le dossier),
	création, activation et désactivation. Les termes sont contrôlés par le serveur (dernier terme =
	solde, somme des pourcentages sous 100, délais) ; l'écran ne contrôle que la forme de la saisie.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		creerCondition,
		DELAIS_TERME,
		modifierCondition,
		VALEURS_TERME,
		type Condition
	} from '#lib/api/echeancier.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import {
		CODE_CONDITION_MAX,
		conditionVide,
		corpsCondition,
		decrireCondition,
		LIBELLE_CONDITION_MAX,
		messageProbleme,
		termeVide,
		type ProblemeCondition
	} from '#lib/echeancier.ts';
	import { chercher } from '#lib/i18n/index.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		conditions: readonly Condition[];
		/** Masquage seulement : le serveur refuse la création hors des rôles admis. */
		peutParametrer: boolean;
		actualiser: () => Promise<void>;
	}

	let { cabinet, dossier, regional, conditions, peutParametrer, actualiser }: Props = $props();

	let saisie = $state(conditionVide());
	let problemes = $state<ProblemeCondition[]>([]);
	let erreur = $state<ErreurApi | null>(null);
	let creee = $state<string | null>(null);
	let enCours = $state(false);

	const delai = (d: string) =>
		chercher(`echeancier.delai.${d}`, { duree: 'N jours', jour: 'J' }) ?? d;

	async function creer(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		erreur = null;
		creee = null;
		const lu = corpsCondition(saisie, regional);
		problemes = lu.ok ? [] : lu.problemes;
		if (!lu.ok) return;
		enCours = true;
		try {
			const c = await creerCondition(api, cabinet, dossier, lu.corps);
			creee = c.code;
			saisie = conditionVide();
			await actualiser();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	async function basculerActif(c: Condition): Promise<void> {
		erreur = null;
		creee = null;
		enCours = true;
		try {
			await modifierCondition(api, cabinet, dossier, c.id, { actif: !c.actif });
			await actualiser();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	const messagesDe = (champ: string, rang?: number): string[] =>
		problemes
			.filter((p) => p.champ === champ && (rang === undefined || ('rang' in p && p.rang === rang)))
			.map(messageProbleme);
</script>

<p class="aide">
	Les modèles d’usage (comptant, 15, 30 et 45 jours, fin du mois suivant…) sont créés avec le
	dossier et restent modifiables ; aucune valeur légale de délai n’est fournie.
</p>

{#if erreur}
	<MessageMetier {erreur} contexte="La condition n’a pas été enregistrée." />
{/if}
{#if creee}
	<div class="message message-succes" role="status">
		<p>Condition <strong class="mono">{creee}</strong> créée.</p>
	</div>
{/if}

{#if conditions.length === 0}
	<p>Aucune condition de règlement dans ce dossier.</p>
{:else}
	<div class="defilement" role="region" aria-label="Conditions de règlement">
		<table class="table-edition">
			<caption>Conditions de règlement</caption>
			<thead>
				<tr>
					<th scope="col">Code</th>
					<th scope="col">Libellé</th>
					<th scope="col">Termes</th>
					<th scope="col">État</th>
					{#if peutParametrer}<th scope="col">Action</th>{/if}
				</tr>
			</thead>
			<tbody>
				{#each conditions as c (c.id)}
					<tr>
						<td class="mono">{c.code}</td>
						<td><bdi>{c.libelle}</bdi></td>
						<td>{decrireCondition(c, regional).join(' ; ')}</td>
						<td>{c.actif ? 'Active' : 'Désactivée'}</td>
						{#if peutParametrer}
							<td>
								<button
									type="button"
									class="bouton bouton-secondaire"
									disabled={enCours}
									aria-label={`${c.actif ? 'Désactiver' : 'Activer'} la condition ${c.code}`}
									onclick={() => basculerActif(c)}
								>
									{c.actif ? 'Désactiver' : 'Activer'}
								</button>
							</td>
						{/if}
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}

{#if peutParametrer}
	<h3>Créer une condition</h3>
	<form onsubmit={creer} novalidate>
		<div class="champ">
			<label for="cond-code">Code ({CODE_CONDITION_MAX} caractères au plus)</label>
			<input
				id="cond-code"
				type="text"
				bind:value={saisie.code}
				aria-invalid={messagesDe('code').length > 0}
			/>
			{#each messagesDe('code') as m (m)}<span class="erreur-champ" role="alert">{m}</span>{/each}
		</div>
		<div class="champ">
			<label for="cond-libelle">Libellé ({LIBELLE_CONDITION_MAX} caractères au plus)</label>
			<input
				id="cond-libelle"
				type="text"
				bind:value={saisie.libelle}
				aria-invalid={messagesDe('libelle').length > 0}
			/>
			{#each messagesDe('libelle') as m (m)}<span class="erreur-champ" role="alert">
					{m}
				</span>{/each}
		</div>

		<fieldset class="groupe">
			<legend>Termes</legend>
			<p class="aide">
				Un terme est un pourcentage du total, un montant fixe ou le solde. Le dernier terme est le
				solde ; le serveur refuse une condition dont les pourcentages dépassent 100.
			</p>
			{#each messagesDe('termes') as m (m)}<span class="erreur-champ" role="alert">{m}</span>{/each}
			{#each saisie.termes as t, i (i)}
				<div class="grille-filtre">
					<div class="champ">
						<label for={`terme-valeur-${i}`}>Terme {i + 1} : valeur</label>
						<select id={`terme-valeur-${i}`} bind:value={t.valeur}>
							{#each VALEURS_TERME as v (v)}
								<option value={v}>
									{v === 'pourcentage'
										? 'Pourcentage du total'
										: v === 'fixe'
											? 'Montant fixe'
											: 'Solde'}
								</option>
							{/each}
						</select>
					</div>
					{#if t.valeur !== 'solde'}
						<div class="champ">
							<label for={`terme-montant-${i}`}>
								{t.valeur === 'pourcentage' ? 'Pourcentage (%)' : `Montant (${regional.devise})`}
							</label>
							<input
								id={`terme-montant-${i}`}
								type="text"
								inputmode="decimal"
								autocomplete="off"
								bind:value={t.montant}
								aria-invalid={messagesDe('terme', i).length > 0}
							/>
						</div>
					{/if}
					<div class="champ">
						<label for={`terme-delai-${i}`}>Délai</label>
						<select id={`terme-delai-${i}`} bind:value={t.delai}>
							{#each DELAIS_TERME as d (d)}
								<option value={d}>{delai(d)}</option>
							{/each}
						</select>
					</div>
					<div class="champ">
						<label for={`terme-jours-${i}`}>Nombre de jours</label>
						<input
							id={`terme-jours-${i}`}
							type="text"
							inputmode="numeric"
							autocomplete="off"
							bind:value={t.jours}
						/>
					</div>
					{#if t.delai === 'jour_du_mois_suivant'}
						<div class="champ">
							<label for={`terme-jour-${i}`}>Jour du mois suivant (0 : fin du mois)</label>
							<input
								id={`terme-jour-${i}`}
								type="text"
								inputmode="numeric"
								autocomplete="off"
								bind:value={t.jour}
							/>
						</div>
					{/if}
				</div>
				{#each messagesDe('terme', i) as m (m)}<span class="erreur-champ" role="alert">
						{m}
					</span>{/each}
				{#if saisie.termes.length > 1}
					<button
						type="button"
						class="bouton bouton-secondaire"
						onclick={() => (saisie.termes = saisie.termes.filter((_, k) => k !== i))}
					>
						Retirer le terme {i + 1}
					</button>
				{/if}
			{/each}
			<div class="barre-actions">
				<button
					type="button"
					class="bouton bouton-secondaire"
					onclick={() => (saisie.termes = [...saisie.termes, termeVide()])}
				>
					Ajouter un terme
				</button>
			</div>
		</fieldset>
		<button type="submit" class="bouton" disabled={enCours}>Créer la condition</button>
	</form>
{/if}

<style>
	.erreur-champ {
		display: block;
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}
</style>
